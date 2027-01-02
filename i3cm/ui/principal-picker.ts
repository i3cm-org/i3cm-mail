// <mail-principal-picker>: a search of people, groups and drones (or of the objects of one type)
// whose choices are ids. It stands in for the picker of the frame and keeps its interface:
// attributes `multiple`, `include`, `ref-type`, `field-id`, `label`; properties `value` (ids: a
// list with `multiple`, else one id or null), `chosen` (`[{id, label, kind}]`, label null without
// a readable name); event `change` with `{value}`, the text field's own `change` stays inside.
// Enter in the text field never sends a surrounding form: with hits shown that answer the text as
// typed it chooses the first (typed on, the hits are stale until the next answer: `aria-busy` on
// the list, Enter chooses nothing). Event `resolved` with `{chosen}` when names of entries set by
// id were read; `change` only when the value changed. On its own (not in a form) and without
// `api` it fires `i3cm-principal-picker` when connected; a search without `api` says so
// (`picker.no_api`).
// Like the form, it imports nothing of the module.
import { ApiError, I3cmElement, el, type Api } from "@i3cm/ui";

/** The list route of each principal kind: its account type or the group type. */
export const PRINCIPAL_TYPES: Record<string, string> = {
  person: "base:PersonAccount",
  group: "base:Group",
  drone: "base:DroneAccount",
};

/** A chosen target: its id, the name shown for it (never the id) and its kind (person, group,
 *  drone, object; null when set by id). */
export interface Pick { id: string; name: string | null; kind?: string | null }

/** The kind of an entry from the type it was found in. */
const kindOf = (type: string): string => Object.keys(PRINCIPAL_TYPES).find((k) => PRINCIPAL_TYPES[k] === type) ?? "object";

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
  /** The text the hits answer: typed on, they are stale until the next answer. */
  private hitsFor = "";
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

  /** The chosen ids: a list with `multiple`, else one id or null. */
  get value(): string[] | string | null {
    const ids = this.picks.map((p) => p.id);
    return this.multiple ? ids : ids[0] ?? null;
  }
  /** Set ids, or entries `{id, label, kind}` (as `chosen` gives them). */
  set value(v: unknown) {
    const given = (Array.isArray(v) ? v : v ? [v] : []) as unknown[];
    const entries: Pick[] = [];
    for (const x of given) {
      const e = typeof x === "string" ? { id: x, name: null, kind: null }
        : x && typeof x === "object" && typeof (x as { id?: unknown }).id === "string"
          ? { id: (x as { id: string }).id, name: typeof (x as { label?: unknown }).label === "string" && (x as { label: string }).label ? (x as { label: string }).label : null, kind: typeof (x as { kind?: unknown }).kind === "string" ? (x as { kind: string }).kind : null }
          : null;
      if (e && e.id && !entries.some((y) => y.id === e.id)) entries.push(e);
    }
    for (const p of this.picks) if (p.name != null && !this.names.has(p.id)) this.names.set(p.id, p.name);
    for (const e of entries) if (e.name != null) this.names.set(e.id, e.name);
    const kinds = new Map(this.picks.map((p) => [p.id, p.kind ?? null]));
    this.picks = (this.multiple ? entries : entries.slice(0, 1)).map((e) => ({ id: e.id, name: this.names.get(e.id) ?? null, kind: e.kind ?? kinds.get(e.id) ?? null }));
    this.draw();
    void this.nameAll();
  }

  /** The chosen entries: `[{id, label, kind}]`, label null for an entry without a readable name. */
  get chosen(): Array<{ id: string; label: string | null; kind: string | null }> {
    return this.picks.map((p) => ({ id: p.id, label: p.name, kind: p.kind ?? null }));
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
    let read = false;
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
      read = read || this.picks.some((x) => x.id === p.id);
      this.draw();
    }
    if (read) this.dispatchEvent(new CustomEvent("resolved", { detail: { chosen: this.chosen }, bubbles: true }));
  }

  connectedCallback(): void {
    (I3cmElement.prototype as unknown as { connectedCallback?: () => void }).connectedCallback?.call(this);
    this.draw();
    // on its own (a form passes its api on to its pickers): the frame sets api and texts
    const inForm = typeof this.closest === "function" && !!this.closest("mail-operation-form, base-operation-form");
    if (!this.api && !inForm) this.dispatchEvent(new CustomEvent("i3cm-principal-picker", { bubbles: true, composed: true }));
  }

  /** The error id of the last failed search (`picker.no_api` without api), or null. */
  private failedId: string | null = null;

  /** Search as the person types: from two characters, one request per type, older answers dropped. */
  async search(q: string): Promise<void> {
    this.query = q;
    const gen = ++this.gen;
    const text = q.trim();
    if (text.length < 2) { this.hits = []; this.hitsFor = q; this.message = null; this.failedId = null; this.draw(); return; }
    if (typeof this.api !== "function") {
      this.hits = []; this.hitsFor = q; this.failedId = "picker.no_api";
      this.message = this.tx("mail-form-picker-no-api", "This search is not connected to the server.");
      this.draw();
      return;
    }
    // the hits shown answer the old text: stale until this answer
    this.draw();
    const found: Pick[] = [];
    try {
      for (const type of this.types) {
        const kind = this.getAttribute("ref-type") ? "object" : kindOf(type);
        const r = await (this.api as Api)(`/v1/types/${encodeURIComponent(type)}/objects?q=${encodeURIComponent(text)}&prefix=true&seats=false&limit=20`);
        const rows = (await r.json()) as Array<{ id?: unknown; displayName?: unknown }>;
        for (const o of Array.isArray(rows) ? rows : []) {
          if (typeof o?.id !== "string" || found.some((p) => p.id === o.id)) continue;
          found.push({ id: o.id, name: typeof o.displayName === "string" && o.displayName ? o.displayName : null, kind });
        }
      }
    } catch (e) {
      if (gen !== this.gen) return;
      this.hits = [];
      this.hitsFor = q;
      this.failedId = e instanceof ApiError ? e.error_id : null;
      this.message = e instanceof ApiError ? e.description ?? e.error_id ?? e.message : String(e);
      this.draw();
      return;
    }
    if (gen !== this.gen) return;
    this.message = null;
    this.failedId = null;
    this.hits = found;
    this.hitsFor = q;
    this.draw();
  }

  /** Choose a hit. */
  choose(p: Pick): void {
    if (this.off) return;
    // a search answer still on its way does not open the hits again
    ++this.gen;
    if (p.name != null) this.names.set(p.id, p.name);
    const before = JSON.stringify(this.value);
    this.picks = this.multiple ? (this.picks.some((x) => x.id === p.id) ? this.picks : [...this.picks, p]) : [p];
    this.hits = [];
    this.query = "";
    this.hitsFor = "";
    this.draw();
    if (JSON.stringify(this.value) !== before) this.fire();
  }

  /** Take a choice off again. */
  unchoose(id: string): void {
    if (this.off || !this.picks.some((p) => p.id === id)) return;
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
  private described: string | null = null;
  private bad = false;
  private off = false;

  /** The text field (for the focus after an error). */
  get input(): HTMLInputElement { this.draw(); return this.parts!.input; }
  /** The ids of the hint and message of the field around it (`aria-describedby`). */
  get describedBy(): string | null { return this.described; }
  set describedBy(v: string | null) { this.described = v || null; this.draw(); }
  /** The field around it is invalid (`aria-invalid`). */
  get invalid(): boolean { return this.bad; }
  set invalid(v: boolean) { this.bad = !!v; this.draw(); }
  /** Nothing can be chosen or removed (while the form sends). */
  get disabled(): boolean { return this.off; }
  set disabled(v: boolean) { this.off = !!v; this.draw(); }

  /** Draw the chips, the hits and the message; the text field stays the same element while typing. */
  draw(): void {
    if (!this.parts) {
      const fieldId = this.getAttribute("field-id") ?? "";
      const listId = `${fieldId || "mail-picker"}-hits`;
      const chosen = el("ul", { class: "mail-chosen" });
      const input = el("input", { type: "search", class: "mail-pick-search", id: fieldId || null, role: "combobox",
        "aria-label": this.getAttribute("label"), "aria-controls": listId, "aria-expanded": "false", "aria-autocomplete": "list",
        placeholder: this.tx("mail-form-search", "Search (2 letters or more)"),
        oninput: (ev: Event) => void this.search(String((ev.target as HTMLInputElement | null)?.value ?? "")),
        // the field's own change is not the picker's: only the picker's change (with detail) leaves it
        onchange: (ev: Event) => { ev.stopPropagation?.(); },
        // Enter never sends the form around the picker: it chooses the first hit, if hits are shown
        onkeydown: (ev: Event) => {
          const k = ev as KeyboardEvent;
          if (k.isComposing || k.key !== "Enter") return;
          k.preventDefault?.();
          if (this.hits.length && this.hitsFor === this.query) this.choose(this.hits[0]);
        } }) as HTMLInputElement;
      const hits = el("ul", { class: "mail-hits", role: "listbox", id: listId, hidden: true });
      const msg = el("p", { class: "mail-error", role: "alert", hidden: true });
      this.parts = { chosen, input, hits, msg };
      this.replaceChildren(el("div", { class: "mail-picker-box" }, chosen, input, hits, msg));
    }
    const { chosen, input, hits, msg } = this.parts;
    if (this.described) input.setAttribute("aria-describedby", this.described); else input.removeAttribute("aria-describedby");
    if (this.bad) input.setAttribute("aria-invalid", "true"); else input.removeAttribute("aria-invalid");
    if (this.off) input.setAttribute("disabled", ""); else input.removeAttribute("disabled");
    chosen.replaceChildren(...this.picks.map((p) => el("li", {}, this.shown(p),
      el("button", { type: "button", class: "mail-unchoose", "aria-label": this.tx("mail-form-remove", "Remove {name}", { name: this.shown(p) }),
        onclick: () => this.unchoose(p.id),
        onkeydown: (ev: Event) => { const k = (ev as KeyboardEvent).key; if (k === "Delete" || k === "Backspace") this.unchoose(p.id); } }, "×"))));
    hits.replaceChildren(...this.hits.map((p) => el("li", { role: "option", "aria-selected": "false" },
      el("button", { type: "button", class: "mail-choose", onclick: () => this.choose(p) }, this.shown(p)))));
    hits.hidden = !this.hits.length;
    // typed on: the hits shown wait for the next answer
    if (this.hits.length && this.hitsFor !== this.query) hits.setAttribute("aria-busy", "true"); else hits.removeAttribute("aria-busy");
    input.setAttribute("aria-expanded", this.hits.length ? "true" : "false");
    if (!this.query) { input.value = ""; input.setAttribute("value", ""); }
    msg.replaceChildren(this.message ?? "");
    msg.hidden = !this.message;
    if (this.failedId) msg.setAttribute("data-error", this.failedId); else msg.removeAttribute("data-error");
  }
}
