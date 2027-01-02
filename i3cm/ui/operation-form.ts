// <mail-operation-form>: a form that calls one operation of a module with the parameters a schema
// describes. It stands in for the operation form of the frame and keeps its interface: attributes
// `operation`, `schema`, `submit-label` or `submit-label-key`, `confirm` and
// `data-confirm-label`, `dry-run-param`, `keep`; properties `schema`, `values`, `ask` (and `mt`);
// methods `submit()`, `dryRun()`, `reset()`; events `done`, `dry-run` and `failed`. It imports
// nothing of the module (its picker is used by its tag), so that replacing it changes only the tag names.
import { ApiError, I3cmElement, el, type Api } from "@i3cm/ui";

/** The kinds of fields. */
export type FieldKind = "text" | "textarea" | "number" | "boolean" | "enum" | "principals" | "ref" | "secret" | "date";

/** One choice of an `enum` field. */
export interface FieldOption { value: string; label?: string; labelKey?: string }

/** One field of the schema: a parameter of the operation. */
export interface FieldDef {
  name: string;
  label?: string;
  labelKey?: string;
  kind: FieldKind;
  required?: boolean;
  default?: unknown;
  hint?: string;
  hintKey?: string;
  options?: FieldOption[];
  /** `enum`, `principals` and `ref`: several values (a list) instead of one. */
  multiple?: boolean;
  /** `ref`: the type whose objects are offered. */
  refType?: string;
  /** `principals`: which carriers are offered (default person and group). */
  include?: Array<"person" | "group" | "drone">;
}

/** A failure as the event `failed` carries it. */
export interface FormError { id: string | null; params: Record<string, unknown>; hint: string | null }

type T = (key: string, args?: Record<string, unknown>) => string;

/** `ns:op` or `ns/op`: the module and the operation, or null. */
export function splitOperation(s: string | null): [string, string] | null {
  const m = /^([A-Za-z][A-Za-z0-9_-]*)[:/]([A-Za-z][A-Za-z0-9_]*)$/.exec(s ?? "");
  return m ? [m[1], m[2]] : null;
}

/** A fresh key for `Idempotency-Key`: one per sending, never reused for other values. */
export function freshKey(): string {
  const c = globalThis.crypto;
  if (c && typeof c.randomUUID === "function") return c.randomUUID();
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}

/** The schema from a list or the JSON of the attribute: `{fields}`, or `{error}` when it is no JSON list. */
export function readSchema(v: unknown): { fields: FieldDef[] } | { error: string } {
  let raw = v;
  if (typeof raw === "string") {
    try { raw = JSON.parse(raw); } catch (e) { return { error: e instanceof Error ? e.message : String(e) }; }
  }
  if (!Array.isArray(raw)) return { error: "not a list of fields" };
  return {
    fields: raw.filter((f): f is FieldDef =>
      !!f && typeof f === "object" && typeof (f as FieldDef).name === "string" && typeof (f as FieldDef).kind === "string"),
  };
}

const isList = (f: FieldDef): boolean => !!f.multiple;

/** The raw state of a field from a value: text for inputs, a boolean, a list of values or ids. */
function rawOf(f: FieldDef, v: unknown): unknown {
  if (f.kind === "boolean") return v === true || v === "true";
  if (f.kind === "principals" || f.kind === "ref" || (f.kind === "enum" && isList(f))) {
    const xs = Array.isArray(v) ? v : v == null || v === "" ? [] : [v];
    return xs.filter((x): x is string => typeof x === "string" && x !== "");
  }
  return v == null ? "" : String(v);
}

/** Why a field stops the sending: it is required and empty, no number, or outside its options. */
export type Invalid = "required" | "number" | "option";

/**
 * The parameters of a call from the raw state: only fields with a value, a boolean always, a
 * number as a number. `{invalid}` names the fields that stop the sending, in the order of the schema.
 */
export function buildParams(schema: FieldDef[], raw: Record<string, unknown>):
  { params: Record<string, unknown> } | { invalid: Array<{ name: string; why: Invalid }> } {
  const params: Record<string, unknown> = {};
  const invalid: Array<{ name: string; why: Invalid }> = [];
  for (const f of schema) {
    const v = raw[f.name];
    const empty = () => { if (f.required) invalid.push({ name: f.name, why: "required" }); };
    switch (f.kind) {
      case "boolean":
        params[f.name] = v === true;
        break;
      case "number": {
        const s = String(v ?? "").trim();
        if (!s) { empty(); break; }
        const n = Number(s.replace(",", "."));
        if (!Number.isFinite(n)) { invalid.push({ name: f.name, why: "number" }); break; }
        params[f.name] = n;
        break;
      }
      case "principals":
      case "ref": {
        const ids = Array.isArray(v) ? v as string[] : [];
        if (!ids.length) { empty(); break; }
        params[f.name] = isList(f) ? ids : ids[0];
        break;
      }
      case "enum": {
        const allowed = (f.options ?? []).map((o) => o.value);
        const xs = isList(f) ? (Array.isArray(v) ? v as string[] : []) : String(v ?? "") ? [String(v)] : [];
        if (!xs.length) { empty(); break; }
        if (xs.some((x) => !allowed.includes(x))) { invalid.push({ name: f.name, why: "option" }); break; }
        params[f.name] = isList(f) ? xs : xs[0];
        break;
      }
      case "textarea":
      case "secret": {
        const s = String(v ?? "");
        if (!s.trim()) { empty(); break; }
        params[f.name] = s;
        break;
      }
      default: {
        const s = String(v ?? "").trim();
        if (!s) { empty(); break; }
        params[f.name] = s;
      }
    }
  }
  return invalid.length ? { invalid } : { params };
}

/** The error of a call as the event carries it. */
export function formError(e: unknown): FormError {
  if (e instanceof ApiError) return { id: e.error_id, params: e.params ?? {}, hint: e.hint };
  return { id: null, params: {}, hint: null };
}

/** The text of a failure: the server's description, else the message. */
function describe(e: unknown): string {
  if (e instanceof ApiError) return e.description ?? e.error_id ?? e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}

type Picker = HTMLElement & { value: string[]; api?: unknown };
type ResultView = HTMLElement & { api?: unknown; t?: unknown; mt?: unknown; result?: unknown };

/**
 * `<mail-operation-form operation="mail:createMailbox">`: one input per field of the schema, a
 * button that sends them (and "Dry run" with `dry-run-param`). Each sending is
 * `POST /v1/modules/{ns}/ops/{op}` with a new `Idempotency-Key`; a repeat after a network failure
 * keeps the key. It checks no rights: the server answers.
 */
export class MailOperationForm extends I3cmElement {
  private fields: FieldDef[] = [];
  private schemaError: string | null = null;
  private schemaProp: FieldDef[] | null = null;
  private raw: Record<string, unknown> = {};
  private preset: Record<string, unknown> = {};
  private pickers = new Map<string, Picker>();
  private invalid = new Map<string, string>();
  private busy = false;
  private errorBox: HTMLElement | null = null;
  private refusal: HTMLElement | null = null;
  private resultView: ResultView | null = null;
  private started = false;
  /** The question before sending is open: nothing else is sent meanwhile. */
  private asking = false;
  /** Per kind of sending, the request that got no answer: the same values again repeat it with
   *  its key. A dry run has its own slot, so one in between keeps the key of the repeat. */
  #pending: { submit: { body: string; key: string } | null; dry: { body: string; key: string } | null } = { submit: null, dry: null };
  /** The question before sending; the page may set its own (true sends; a Promise is awaited,
   *  a failure counts as no). */
  ask: (question: string) => boolean | Promise<boolean> = (q) => (typeof globalThis.confirm === "function" ? globalThis.confirm(q) : true);
  /** The texts of the module of `operation`; without them the element's own `t`. */
  mt: T | null = null;
  /** The answer of the last successful sending (read only). */
  result: unknown = undefined;
  /** The error of the last refused sending (read only). */
  error: FormError | null = null;

  get schema(): FieldDef[] { return this.fields; }
  set schema(v: FieldDef[] | string | null) {
    this.schemaProp = v == null ? null : Array.isArray(v) ? v : null;
    if (typeof v === "string") this.setAttribute("schema", v);
    this.loadSchema();
    this.draw();
  }

  /** The values of the fields as parameters, without secrets; picked fields as ids. */
  get values(): Record<string, unknown> {
    let fields = this.fields.filter((f) => f.kind !== "secret").map((f) => ({ ...f, required: false }));
    const b = buildParams(fields, this.raw);
    if ("params" in b) return b.params;
    // a field that cannot be sent is left out of the values
    fields = fields.filter((f) => !b.invalid.some((x) => x.name === f.name));
    const again = buildParams(fields, this.raw);
    return "params" in again ? again.params : {};
  }
  /** Fill the form: missing fields take their default, secrets are not taken. */
  set values(v: Record<string, unknown>) {
    this.preset = { ...(v ?? {}) };
    if (!this.started && !this.schemaProp) this.loadSchema();
    this.fill();
    this.draw();
  }

  private loadSchema(): void {
    const r = readSchema(this.schemaProp ?? this.getAttribute("schema") ?? []);
    if ("error" in r) { this.fields = []; this.schemaError = r.error; }
    else { this.fields = r.fields; this.schemaError = null; }
    this.fill();
  }

  /** The fields back to the values set last and the defaults; secrets empty. */
  private fill(): void {
    const raw: Record<string, unknown> = {};
    for (const f of this.fields) {
      const v = f.kind === "secret" ? undefined : Object.hasOwn(this.preset, f.name) ? this.preset[f.name] : f.default;
      raw[f.name] = rawOf(f, v);
      const p = this.pickers.get(f.name);
      if (p) p.value = raw[f.name] as string[];
    }
    this.raw = raw;
    this.invalid.clear();
  }

  /** Empty the form: the values set last and the defaults, no message, no answer. */
  reset(): void {
    this.fill();
    this.errorBox = null;
    this.refusal = null;
    this.resultView = null;
    this.#pending = { submit: null, dry: null };
    this.draw();
  }

  override update(): void {
    if (!this.started) {
      this.started = true;
      if (!this.schemaProp) this.loadSchema();
    }
    for (const p of this.pickers.values()) Object.assign(p, { api: this.api, t: this.mt ?? this.t });
    this.draw();
  }

  /** A text of the module of `operation` (labels, hints, options, the submit label). */
  private mtext(key: string | undefined, fallback: string | undefined): string {
    const t = (this.mt ?? this.t) as T;
    if (key) {
      const s = t(key);
      if (s && s !== key) return s;
    }
    return fallback ?? key ?? "";
  }

  /** A text of the form itself. */
  private ftext(key: string, fallback: string, args: Record<string, unknown> = {}): string {
    // the stand-in is module code: its own texts are the module's
    const s = ((this.mt ?? this.t) as T)(key, args);
    if (s && s !== key) return s;
    return fallback.replace(/\{(\w+)\}/g, (_, k: string) => String(args[k] ?? ""));
  }

  private labelOf(f: FieldDef): string {
    return this.mtext(f.labelKey, f.label ?? f.name);
  }

  private submitLabel(): string {
    return this.mtext(this.getAttribute("submit-label-key") ?? undefined, this.getAttribute("submit-label") ?? undefined) || this.ftext("mail-form-run", "Run");
  }

  /** The question before sending: `data-confirm-label` (a text of the module), else `confirm`. */
  private question(): string | null {
    const key = this.getAttribute("data-confirm-label");
    const plain = this.getAttribute("confirm");
    if (!key && plain == null) return null;
    const q = this.mtext(key ?? undefined, plain ?? undefined);
    return q || key || plain || null;
  }

  /** Send the form. Resolves to the answer, or null when nothing was sent or it was refused. */
  submit(): Promise<unknown> { return this.send(false); }

  /** Send it with `dry-run-param` set to true: no question, the fields stay as they are. */
  dryRun(): Promise<unknown> { return this.send(true); }

  private async send(dry: boolean): Promise<unknown> {
    if (this.busy || this.asking) return null;
    // without the parameter there is no dry run: nothing is sent
    if (dry && !this.getAttribute("dry-run-param")) return null;
    const name = splitOperation(this.getAttribute("operation"));
    if (!name || this.schemaError) {
      this.errorBox = el("p", { class: "mail-error", role: "alert" },
        this.schemaError ? this.ftext("mail-form-bad-schema", "The form's schema is not readable: {error}", { error: this.schemaError })
          : this.ftext("mail-form-bad-operation", "The form names no operation (ns:op)."));
      this.draw();
      return null;
    }
    const b = buildParams(this.fields, this.raw);
    this.invalid.clear();
    if ("invalid" in b) {
      for (const { name: n, why } of b.invalid) {
        this.invalid.set(n, why === "required" ? this.ftext("mail-form-required", "Required.")
          : why === "number" ? this.ftext("mail-form-not-a-number", "Not a number.") : this.ftext("mail-form-not-an-option", "Not one of the choices."));
      }
      this.errorBox = null;
      this.draw(b.invalid[0].name);
      return null;
    }
    const dryParam = this.getAttribute("dry-run-param");
    if (dryParam) b.params[dryParam] = dry;
    if (!dry) {
      const q = this.question();
      if (q) {
        this.asking = true;
        let yes = false;
        try { yes = (await this.ask(q)) === true; } catch { yes = false; } finally { this.asking = false; }
        if (!yes) return null;
      }
    }
    const [ns, op] = name;
    const body = JSON.stringify(b.params);
    const slot = dry ? "dry" : "submit";
    const waiting = this.#pending[slot];
    const key = waiting && waiting.body === body ? waiting.key : freshKey();
    this.busy = true;
    this.errorBox = null;
    this.refusal = null;
    this.resultView = null;
    this.draw();
    const api = this.api as Api;
    let answered = false;
    try {
      const r = await api(`/v1/modules/${encodeURIComponent(ns)}/ops/${encodeURIComponent(op)}`, {
        method: "POST",
        headers: { "Content-Type": "application/json", "Idempotency-Key": key, "X-I3cm-Request": "1" },
        body,
      });
      answered = true;
      const text = await r.text();
      let result: unknown = {};
      if (text) { try { result = JSON.parse(text); } catch { result = text; } }
      this.#pending[slot] = null;
      this.result = result;
      this.error = null;
      this.busy = false;
      if (!dry) {
        if (this.hasAttribute("keep")) this.clearSecrets(); else this.fill();
      }
      this.resultView = this.answerView(result);
      this.draw();
      this.dispatchEvent(new CustomEvent(dry ? "dry-run" : "done", { detail: { result }, bubbles: true }));
      return result;
    } catch (e) {
      answered = answered || e instanceof ApiError;
      // no answer: the same values again repeat this request with its key, and a secret stays
      this.#pending[slot] = answered ? null : { body, key };
      if (answered && !dry) this.clearSecrets();
      this.error = formError(e);
      this.busy = false;
      this.errorBox = el("div", { class: "mail-error", role: "alert" },
        el("p", {}, describe(e)), this.error.hint ? el("p", { class: "mail-hint" }, this.error.hint) : null);
      this.refusal = this.protectedLine(e);
      const at = this.error.params.field;
      const focus = typeof at === "string" && this.fields.some((f) => f.name === at) ? at : null;
      if (focus) this.invalid.set(focus, describe(e));
      this.draw(focus);
      this.dispatchEvent(new CustomEvent("failed", { detail: dry ? { error: this.error, dryRun: true } : { error: this.error }, bubbles: true }));
      return null;
    }
  }

  /** The answer under the buttons, shown by the frame's answer view as `<base-action>` does. */
  private answerView(result: unknown): ResultView {
    const v = el("base-action-result") as ResultView;
    Object.assign(v, { api: this.api, mt: this.mt ?? this.t });
    v.result = result;
    return v;
  }

  /** Under a refusal `room.protected`: the line of the frame that names and links the room. */
  private protectedLine(e: unknown): HTMLElement | null {
    if (!(e instanceof ApiError) || e.error_id !== "room.protected") return null;
    const room = e.params?.room;
    if (typeof room !== "string" || !room) return null;
    const line = el("base-protected-by", { room, refusal: true }) as HTMLElement & { api?: unknown };
    line.api = this.api;
    return line;
  }

  private clearSecrets(): void {
    for (const f of this.fields) if (f.kind === "secret") this.raw[f.name] = "";
  }

  /** Set the raw input of a field (what typing does). */
  setInput(name: string, value: unknown): void {
    const f = this.fields.find((x) => x.name === name);
    if (!f) return;
    this.raw[name] = f.kind === "boolean" ? value === true : Array.isArray(value) ? value : String(value ?? "");
  }

  private pickerOf(f: FieldDef, id: string): Picker {
    let p = this.pickers.get(f.name);
    if (!p) {
      p = el("mail-principal-picker", {
        multiple: isList(f), "field-id": id, label: this.labelOf(f),
        include: f.kind === "principals" ? (f.include ?? ["person", "group"]).join(" ") : null,
        "ref-type": f.kind === "ref" ? f.refType ?? null : null,
      }) as Picker;
      p.addEventListener("change", (ev: Event) => { this.raw[f.name] = [...((ev as CustomEvent).detail?.value ?? [])]; });
      Object.assign(p, { api: this.api, t: this.mt ?? this.t });
      p.value = (this.raw[f.name] as string[] | undefined) ?? [];
      this.pickers.set(f.name, p);
    }
    return p;
  }

  private fieldView(f: FieldDef): HTMLElement {
    const id = `${this.getAttribute("operation") ?? "op"}-${f.name}`.replace(/[^A-Za-z0-9_-]/g, "-");
    const hintText = f.hint || f.hintKey ? this.mtext(f.hintKey, f.hint) : "";
    const bad = this.invalid.get(f.name) ?? null;
    const hint = hintText ? el("span", { class: "mail-hint", id: `${id}-hint` }, hintText) : null;
    const msg = bad ? el("span", { class: "mail-field-error", id: `${id}-error` }, bad) : null;
    const described = [hint ? `${id}-hint` : null, msg ? `${id}-error` : null].filter(Boolean).join(" ") || null;
    const common = { id, name: f.name, disabled: this.busy, "aria-describedby": described, "aria-invalid": bad ? "true" : null,
      "aria-required": f.required ? "true" : null, "data-focus": f.name };
    const value = this.raw[f.name];
    const onInput = (ev: Event) => {
      const tgt = ev.target as HTMLInputElement | null;
      this.setInput(f.name, f.kind === "boolean" ? !!tgt?.checked : tgt?.value ?? "");
    };
    const label = this.labelOf(f) + (f.required ? " *" : "");
    let input: HTMLElement;
    switch (f.kind) {
      case "boolean":
        return el("div", { class: "mail-field mail-check", "data-field": f.name },
          el("label", {}, el("input", { ...common, type: "checkbox", checked: value === true, onchange: onInput }), " ", this.labelOf(f)), hint, msg);
      case "textarea":
        input = el("textarea", { ...common, rows: "3", oninput: onInput });
        (input as HTMLTextAreaElement).value = String(value ?? "");
        break;
      case "enum":
        if (isList(f)) {
          const chosen = (value as string[] | undefined) ?? [];
          return el("fieldset", { class: "mail-field mail-choices", "data-field": f.name, "aria-describedby": described, "aria-invalid": bad ? "true" : null },
            el("legend", {}, label),
            (f.options ?? []).map((o) => el("label", {}, el("input", { type: "checkbox", value: o.value, checked: chosen.includes(o.value), disabled: this.busy, "data-focus": `${f.name}:${o.value}`,
              onchange: (ev: Event) => {
                const on = !!(ev.target as HTMLInputElement | null)?.checked;
                const now = ((this.raw[f.name] as string[] | undefined) ?? []).filter((x) => x !== o.value);
                this.raw[f.name] = on ? [...now, o.value] : now;
              } }), " ", this.mtext(o.labelKey, o.label ?? o.value))),
            hint, msg);
        }
        input = el("select", { ...common, onchange: onInput },
          el("option", { value: "" }, this.ftext("mail-form-none", "—")),
          (f.options ?? []).map((o) => el("option", { value: o.value, selected: value === o.value }, this.mtext(o.labelKey, o.label ?? o.value))));
        break;
      case "principals":
      case "ref":
        return el("div", { class: "mail-field mail-picker", "data-field": f.name },
          el("label", { for: id }, label), this.pickerOf(f, id), hint, msg);
      default:
        input = el("input", {
          ...common,
          type: f.kind === "secret" ? "password" : f.kind === "number" ? "text" : f.kind === "date" ? "date" : "text",
          inputmode: f.kind === "number" ? "decimal" : null,
          autocomplete: f.kind === "secret" ? "new-password" : null,
          oninput: onInput,
        });
        // the value as a property, never as an attribute: a secret must not stand in the DOM
        (input as HTMLInputElement).value = String(value ?? "");
    }
    return el("div", { class: "mail-field", "data-field": f.name }, el("label", { for: id }, label), input, hint, msg);
  }

  /** Draw the form; `focus` names a field that takes the focus (the first invalid one). */
  draw(focus: string | null = null): void {
    if (!this.started && !this.schemaProp && !this.hasAttribute("schema")) return;
    if (this.schemaError) {
      this.replaceChildren(el("p", { class: "mail-error", role: "alert" },
        this.ftext("mail-form-bad-schema", "The form's schema is not readable: {error}", { error: this.schemaError })));
      return;
    }
    const dry = this.getAttribute("dry-run-param");
    this.replaceChildren(el("div", { class: "mail-form", "aria-busy": this.busy ? "true" : null },
      this.errorBox, this.refusal,
      this.fields.map((f) => this.fieldView(f)),
      el("div", { class: "mail-form-buttons" },
        el("button", { type: "button", class: "mail-submit", disabled: this.busy, onclick: () => void this.submit() }, this.submitLabel()),
        dry ? el("button", { type: "button", class: "mail-dry-run", disabled: this.busy, onclick: () => void this.dryRun() }, this.ftext("mail-form-dry-run", "Dry run")) : null,
        this.busy ? el("span", { class: "mail-status", "aria-busy": "true" }, this.ftext("mail-form-sending", "Sending…")) : null),
      this.resultView));
    if (focus) {
      const target = this.querySelector(`[data-focus="${focus}"]`) as HTMLElement | null;
      if (target) target.focus();
      else this.pickers.get(focus)?.querySelector<HTMLElement>("input")?.focus();
    }
  }
}
