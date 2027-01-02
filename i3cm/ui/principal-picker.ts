// <mail-principal-picker>: a search of people, groups and drones (or of the objects of one type)
// whose choices are ids. It stands in for the picker of the frame and keeps its interface:
// attributes `multiple`, `include`, `ref-type`, `field-id`, `label`; property `value` (ids);
// event `change` with `{value}`. Like the form, it imports nothing of the module.
import { ApiError, I3cmElement, el, type Api } from "@i3cm/ui";

/** The list route of each principal kind: its account type or the group type. */
export const PRINCIPAL_TYPES: Record<string, string> = {
  person: "base:PersonAccount",
  group: "base:Group",
  drone: "base:DroneAccount",
};

/** A chosen target: its id and the name shown for it (never the id while a name can be read). */
export interface Pick { id: string; name: string | null }

type T = (key: string, args?: Record<string, unknown>) => string;

/** The kinds of `include` (a list or a string with commas or blanks); person and group by default. */
export function includeOf(v: unknown): string[] {
  const raw = Array.isArray(v) ? v : typeof v === "string" ? v.split(/[\s,]+/) : [];
  const kinds = raw.filter((k): k is string => typeof k === "string" && Object.hasOwn(PRINCIPAL_TYPES, k));
  return kinds.length ? [...new Set(kinds)] : ["person", "group"];
}

/** The display name of an object as `GET /v1/objects/{id}` answers it, or null. */
function nameOf(o: unknown): string | null {
  const types = (o as { types?: Array<{ displayName?: unknown }> } | null)?.types;
  const n = Array.isArray(types) ? types.find((x) => typeof x?.displayName === "string" && x.displayName)?.displayName : null;
  return typeof n === "string" ? n : null;
}

export class MailPrincipalPicker extends I3cmElement {
  private picks: Pick[] = [];
  private hits: Pick[] = [];
  private gen = 0;
  private query = "";
  private message: string | null = null;
  /** Ids whose names are read, once each. */
  private naming = new Set<string>();
  /** The names read, by id (null: none readable), for every pick of that id. */
  private names = new Map<string, string | null>();

  get multiple(): boolean { return this.hasAttribute("multiple"); }
  /** The types searched: `ref-type`, else the account and group types of `include`. */
  get types(): string[] {
    const ref = this.getAttribute("ref-type");
    return ref ? [ref] : includeOf(this.getAttribute("include")).map((k) => PRINCIPAL_TYPES[k]);
  }

  /** The chosen ids. */
  get value(): string[] { return this.picks.map((p) => p.id); }
  set value(v: string[] | string | null) {
    const ids = (Array.isArray(v) ? v : v ? [v] : []).filter((x): x is string => typeof x === "string" && x !== "");
    for (const p of this.picks) if (p.name != null && !this.names.has(p.id)) this.names.set(p.id, p.name);
    this.picks = (this.multiple ? ids : ids.slice(0, 1)).map((id) => ({ id, name: this.names.get(id) ?? null }));
    this.draw();
    void this.nameAll();
  }

  override update(): void {
    this.draw();
    void this.nameAll();
  }

  private tx(key: string, fallback: string, args: Record<string, unknown> = {}): string {
    const s = (this.t as T)(key, args);
    if (s && s !== key) return s;
    return fallback.replace(/\{(\w+)\}/g, (_, k: string) => String(args[k] ?? ""));
  }

  /** Read the names of preset ids (`GET /v1/objects/{id}`); an unreadable one keeps a neutral name. */
  private async nameAll(): Promise<void> {
    const api = this.api as Api | undefined;
    if (!api) return;
    for (const p of this.picks) {
      if (p.name != null || this.naming.has(p.id) || this.names.has(p.id)) continue;
      this.naming.add(p.id);
      let name: string | null = null;
      try {
        name = nameOf(await (await api(`/v1/objects/${encodeURIComponent(p.id)}`)).json());
      } catch {
        name = null;
      }
      // by id: a value set again meanwhile has new picks of the same id
      this.names.set(p.id, name);
      this.naming.delete(p.id);
      for (const x of this.picks) if (x.id === p.id) x.name = name;
      this.draw();
    }
  }

  /** Search as the person types: from two characters, one request per type, older answers dropped. */
  async search(q: string): Promise<void> {
    this.query = q;
    const gen = ++this.gen;
    const text = q.trim();
    if (text.length < 2) { this.hits = []; this.draw(); return; }
    const found: Pick[] = [];
    try {
      for (const type of this.types) {
        const r = await (this.api as Api)(`/v1/types/${encodeURIComponent(type)}/objects?q=${encodeURIComponent(text)}&prefix=true&seats=false&limit=20`);
        const rows = (await r.json()) as Array<{ id?: unknown; displayName?: unknown }>;
        for (const o of Array.isArray(rows) ? rows : []) {
          if (typeof o?.id !== "string" || found.some((p) => p.id === o.id)) continue;
          found.push({ id: o.id, name: typeof o.displayName === "string" && o.displayName ? o.displayName : null });
        }
      }
    } catch (e) {
      if (gen !== this.gen) return;
      this.hits = [];
      this.message = e instanceof ApiError ? e.description ?? e.error_id ?? e.message : String(e);
      this.draw();
      return;
    }
    if (gen !== this.gen) return;
    this.message = null;
    this.hits = found;
    this.draw();
  }

  /** Choose a hit. */
  choose(p: Pick): void {
    // a search answer still on its way does not open the hits again
    ++this.gen;
    if (p.name != null) this.names.set(p.id, p.name);
    this.picks = this.multiple ? (this.picks.some((x) => x.id === p.id) ? this.picks : [...this.picks, p]) : [p];
    this.hits = [];
    this.query = "";
    this.draw();
    this.fire();
  }

  /** Take a choice off again. */
  unchoose(id: string): void {
    this.picks = this.picks.filter((p) => p.id !== id);
    this.draw();
    this.fire();
  }

  private fire(): void {
    this.dispatchEvent(new CustomEvent("change", { detail: { value: this.value }, bubbles: true }));
  }

  private shown(p: Pick): string {
    return p.name ?? this.tx("mail-form-unnamed", "(no name)");
  }

  private parts: { chosen: HTMLElement; input: HTMLInputElement; hits: HTMLElement; msg: HTMLElement } | null = null;

  /** Draw the chips, the hits and the message; the text field stays the same element while typing. */
  draw(): void {
    if (!this.parts) {
      const fieldId = this.getAttribute("field-id") ?? "";
      const listId = `${fieldId || "mail-picker"}-hits`;
      const chosen = el("ul", { class: "mail-chosen" });
      const input = el("input", { type: "search", class: "mail-pick-search", id: fieldId || null, role: "combobox",
        "aria-label": this.getAttribute("label"), "aria-controls": listId, "aria-expanded": "false", "aria-autocomplete": "list",
        placeholder: this.tx("mail-form-search", "Search (2 letters or more)"),
        oninput: (ev: Event) => void this.search(String((ev.target as HTMLInputElement | null)?.value ?? "")) }) as HTMLInputElement;
      const hits = el("ul", { class: "mail-hits", role: "listbox", id: listId, hidden: true });
      const msg = el("p", { class: "mail-error", role: "alert", hidden: true });
      this.parts = { chosen, input, hits, msg };
      this.replaceChildren(el("div", { class: "mail-picker-box" }, chosen, input, hits, msg));
    }
    const { chosen, input, hits, msg } = this.parts;
    chosen.replaceChildren(...this.picks.map((p) => el("li", {}, this.shown(p),
      el("button", { type: "button", class: "mail-unchoose", "aria-label": this.tx("mail-form-remove", "Remove {name}", { name: this.shown(p) }),
        onclick: () => this.unchoose(p.id),
        onkeydown: (ev: Event) => { const k = (ev as KeyboardEvent).key; if (k === "Delete" || k === "Backspace") this.unchoose(p.id); } }, "×"))));
    hits.replaceChildren(...this.hits.map((p) => el("li", { role: "option", "aria-selected": "false" },
      el("button", { type: "button", class: "mail-choose", onclick: () => this.choose(p) }, this.shown(p)))));
    hits.hidden = !this.hits.length;
    input.setAttribute("aria-expanded", this.hits.length ? "true" : "false");
    if (!this.query) { input.value = ""; input.setAttribute("value", ""); }
    msg.replaceChildren(this.message ?? "");
    msg.hidden = !this.message;
  }
}
