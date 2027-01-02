// <mail-operation-form>: a form that calls one operation of a module with the parameters a schema
// describes. It stands in for the operation form of the frame (<base-operation-form>) and keeps
// its interface: attributes `operation`, `schema`, `submit-label` or `submit-label-key`, `confirm`
// and `data-confirm-label`, `dry-run-param`, `keep`; properties `api`, `t`, `mt`, `open`, `save`,
// `schema`, `values`, `ask`; methods `submit()`, `dryRun()`, `reset()`; events `done`, `dry-run`,
// `failed` and, connected without `api` or when `operation` changes, `i3cm-operation-form`. The
// body is fixed before the question; while it is open the fields are locked and `values =` and
// `reset()` wait for the answer. It imports nothing of the module (its picker is used by its tag),
// so that replacing it changes only the tag names. Being module code, its own texts are the
// module's (`mt`, else `t`). The answer is shown by the frame's <base-action-result>, which the
// frame registers (the kernel's `@i3cm/ui` does not export it; outside the frame it is not drawn).
import { ApiError, I3cmElement, el, type Api } from "@i3cm/ui";

/** The kinds of fields. */
export const FIELD_KINDS = ["text", "textarea", "number", "boolean", "enum", "date", "secret", "principals", "ref"] as const;
export type FieldKind = (typeof FIELD_KINDS)[number];

/** One choice of an `enum` field. */
export interface FieldOption { value: string; label?: string; labelKey?: string }

/** One field of the schema: a parameter of the operation. A field without `kind` is `text`. */
export interface FieldDef {
  name: string;
  label?: string;
  labelKey?: string;
  kind?: FieldKind;
  required?: boolean;
  default?: unknown;
  hint?: string;
  hintKey?: string;
  options?: Array<FieldOption | string>;
  /** `enum`, `principals` and `ref`: several values (a list) instead of one. */
  multiple?: boolean;
  /** `ref`: the type whose objects are offered. */
  refType?: string;
  /** `principals`: which kinds are offered (default person and group). */
  include?: Array<"person" | "group" | "drone">;
}

/** A field as the form uses it (normalized). */
export interface Field {
  name: string; kind: FieldKind; label?: string; labelKey?: string; required: boolean; default: unknown;
  hint?: string; hintKey?: string; options: FieldOption[]; multiple: boolean; refType?: string; include?: string[];
}

/** A failure as the event `failed` carries it. */
export interface FormError { id: string | null; params: Record<string, unknown>; hint: string | null }

type T = (key: string, args?: Record<string, unknown>) => string;
type Raw = Record<string, unknown>;
const PICKED = new Set<string>(["principals", "ref"]);
const str = (v: unknown): string => (typeof v === "string" ? v : v == null ? "" : String(v));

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

/**
 * Whether a failed sending may have run at the server, so that the same values go again with the
 * same `Idempotency-Key` (and a secret stays filled): no answer (a network failure),
 * `idempotency.in_progress` (the same sending still running), or a gateway's 502, 503 or 504
 * without an error id. Every other answer, also a 503 with an error id (`tenant.syncing`), is a
 * refusal and spends the key.
 */
export function keepsKey(e: unknown): boolean {
  if (!(e instanceof ApiError)) return true;
  if (e.error_id === "idempotency.in_progress") return true;
  return !e.error_id && [502, 503, 504].includes(e.status);
}

/** A schema the form cannot show: not JSON, or a field of an unknown kind. */
export class SchemaError extends Error {
  field: string | null; kind: unknown;
  constructor(message: string, field: string | null = null, kind: unknown = undefined) { super(message); this.name = "SchemaError"; this.field = field; this.kind = kind; }
}

const option = (o: unknown): FieldOption => (o && typeof o === "object"
  ? { value: str((o as FieldOption).value), label: (o as FieldOption).label == null ? undefined : str((o as FieldOption).label), labelKey: (o as FieldOption).labelKey == null ? undefined : str((o as FieldOption).labelKey) }
  : { value: str(o), label: str(o) });

/**
 * The schema normalized, from a list or the JSON of the attribute. An entry without a name is left
 * out, a name given twice counts once; a field without `kind` is `text`; a `ref` without
 * `refType` is left out. Text that is not JSON, or a kind not in FIELD_KINDS, throws a
 * SchemaError: the form then shows no field (a misspelt "secret" must not become a text field).
 */
export function readSchema(v: unknown): Field[] {
  let raw = v;
  if (typeof raw === "string") {
    if (raw === "") return [];
    try { raw = JSON.parse(raw); } catch { throw new SchemaError("not JSON"); }
  }
  const seen = new Set<string>(), out: Field[] = [];
  for (const f of Array.isArray(raw) ? raw as FieldDef[] : []) {
    if (!f || typeof f !== "object" || typeof f.name !== "string" || !f.name || seen.has(f.name)) continue;
    if (f.kind != null && !(FIELD_KINDS as readonly string[]).includes(f.kind)) throw new SchemaError(`unknown kind ${JSON.stringify(f.kind)} of the field ${JSON.stringify(f.name)}`, f.name, f.kind);
    const kind: FieldKind = f.kind ?? "text";
    if (kind === "ref" && !(typeof f.refType === "string" && f.refType)) continue;
    seen.add(f.name);
    out.push({
      name: f.name, kind,
      label: f.label == null ? undefined : str(f.label), labelKey: f.labelKey == null ? undefined : str(f.labelKey),
      required: f.required === true, default: f.default,
      hint: f.hint == null ? undefined : str(f.hint), hintKey: f.hintKey == null ? undefined : str(f.hintKey),
      options: kind === "enum" && Array.isArray(f.options) ? f.options.map(option).filter((o) => o.value !== "") : [],
      multiple: f.multiple === true && (kind === "enum" || PICKED.has(kind)),
      refType: kind === "ref" ? f.refType : undefined,
      include: kind === "principals" && Array.isArray(f.include) ? f.include.filter((x) => typeof x === "string") : undefined,
    });
  }
  return out;
}

/** The id of a chosen entry (an id, or `{id, …}`). */
const idOf = (v: unknown): string => (typeof v === "string" ? v : v && typeof v === "object" && typeof (v as { id?: unknown }).id === "string" ? (v as { id: string }).id : "");

/** The raw value of a field from a given value: text as text, a boolean, a list of entries or values. */
function rawOf(f: Field, v: unknown): unknown {
  if (f.kind === "boolean") return v === true || v === "true";
  if (PICKED.has(f.kind)) return ([] as unknown[]).concat(v ?? []).filter((x) => idOf(x));
  if (f.kind === "enum" && f.multiple) return ([] as unknown[]).concat(v ?? []).map(str).filter(Boolean);
  if (f.kind === "secret") return "";
  return v == null ? "" : str(v);
}

/** The raw values of the form: `values` over each field's default (a secret always starts empty). */
export function startValues(schema: Field[], values: Raw = {}): Raw {
  const given = values && typeof values === "object" ? values : {};
  return Object.fromEntries(schema.map((f) => [f.name, rawOf(f, Object.hasOwn(given, f.name) ? given[f.name] : f.default)]));
}

/** Whether a raw value counts as not set (an empty text, an empty list; a boolean is always set). */
export function isEmpty(f: Field, v: unknown): boolean {
  if (f.kind === "boolean") return false;
  if (Array.isArray(v)) return v.length === 0;
  return str(v).trim() === "";
}

const DECIMAL = /^[+-]?(?:\d+(?:[.,]\d*)?|[.,]\d+)$/;
/** A number as a person types it: decimal digits, an optional sign, at most one separator (`,` or
 *  `.`). Anything else (an exponent, hex, thousands separators, words) is NaN. */
export function parseNumber(text: unknown): number {
  const s = str(text).trim();
  return DECIMAL.test(s) ? Number(s.replace(",", ".")) : NaN;
}

/** Whether a text is a date `YYYY-MM-DD` that exists in the calendar. */
export function isDate(text: unknown): boolean {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(str(text).trim());
  if (!m) return false;
  const d = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3]));
  return d.getUTCFullYear() === +m[1] && d.getUTCMonth() === +m[2] - 1 && d.getUTCDate() === +m[3];
}

/** Why a field stops the sending. */
export type Invalid = "required" | "number" | "date" | "option";

/** What stops sending, by field name: a required field not set, a number that is none, a date
 *  that is not `YYYY-MM-DD` (also one preset through `values`), a value outside the options. */
export function checkValues(schema: Field[], raw: Raw): Record<string, Invalid> {
  const out: Record<string, Invalid> = {};
  for (const f of schema) {
    const v = raw[f.name];
    if (isEmpty(f, v)) { if (f.required) out[f.name] = "required"; continue; }
    if (f.kind === "number" && !Number.isFinite(parseNumber(v))) out[f.name] = "number";
    if (f.kind === "date" && !isDate(v)) out[f.name] = "date";
    if (f.kind === "enum" && f.options.length) {
      const known = new Set(f.options.map((o) => o.value));
      if (([] as unknown[]).concat(v).some((x) => !known.has(str(x)))) out[f.name] = "option";
    }
  }
  return out;
}

/**
 * The JSON body: every field that is set, as its kind sends it (text as written, a number as a
 * number, a date as `YYYY-MM-DD`, a choice as its value, a picked field as one id or a list);
 * fields not set are left out, a boolean always goes. `dryRunParam`: a dry run always sends it as
 * true, also over a field of that name; otherwise a field of that name sends its value, and
 * without one it is sent as false.
 */
export function operationBody(schema: Field[], raw: Raw, dryRunParam: string | null = null, dryRun = false): Raw {
  const body: Raw = {};
  for (const f of schema) {
    const v = raw[f.name];
    if (f.kind === "boolean") { body[f.name] = v === true; continue; }
    if (isEmpty(f, v)) continue;
    if (PICKED.has(f.kind)) { const ids = ([] as unknown[]).concat(v).map(idOf).filter(Boolean); body[f.name] = f.multiple ? ids : ids[0]; }
    else if (f.kind === "enum") body[f.name] = f.multiple ? ([] as unknown[]).concat(v) : str(v);
    else if (f.kind === "number") body[f.name] = parseNumber(v);
    else if (f.kind === "date") body[f.name] = str(v).trim();
    else body[f.name] = str(v);
  }
  if (dryRunParam) {
    if (dryRun) body[dryRunParam] = true;
    else if (!schema.some((f) => f.name === dryRunParam)) body[dryRunParam] = false;
  }
  return body;
}

/** The values to read back (`values`): the raw values, secrets left out, picked fields as ids (a
 *  list with `multiple`, one id or null otherwise). */
export function shownValues(schema: Field[], raw: Raw): Raw {
  const out: Raw = {};
  for (const f of schema) {
    if (f.kind === "secret") continue;
    const v = raw[f.name];
    if (PICKED.has(f.kind)) { const ids = ([] as unknown[]).concat(v ?? []).map(idOf).filter(Boolean); out[f.name] = f.multiple ? ids : ids[0] ?? null; }
    else if (f.kind === "enum" && f.multiple) out[f.name] = ([] as unknown[]).concat(v ?? []);
    else out[f.name] = v;
  }
  return out;
}

/** A failure of the form itself (no server asked). */
class LocalError extends Error {
  error_id: string;
  constructor(id: string, message: string) { super(message); this.error_id = id; }
}

/** The detail of `failed`: `{id, params, hint}` (id null for a failure without an error body). */
export function formError(e: unknown): FormError {
  if (e instanceof ApiError) return { id: e.error_id, params: e.params ?? {}, hint: e.hint };
  if (e instanceof LocalError) return { id: e.error_id, params: {}, hint: null };
  return { id: null, params: {}, hint: null };
}

/** The text of a failure: the server's description, else the message. */
function describe(e: unknown): string {
  if (e instanceof ApiError) return e.description ?? e.error_id ?? e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}

type Picker = HTMLElement & { value: unknown; chosen?: unknown[]; api?: unknown; t?: unknown; invalid?: boolean; describedBy?: string | null; disabled?: boolean; input?: HTMLElement };
type ResultView = HTMLElement & { api?: unknown; t?: unknown; mt?: unknown; save?: unknown; result?: unknown };
interface Row { f: Field; root: HTMLElement; input: HTMLInputElement | null; inputs: HTMLInputElement[] | null; picker: Picker | null; err: HTMLElement; hintId: string | null }

let seq = 0;

/**
 * `<mail-operation-form operation="mail:createMailbox">`: one input per field of the schema, a
 * button that sends them (and "Dry run" with `dry-run-param`). Each sending is
 * `POST /v1/modules/{ns}/ops/{op}` with a new `Idempotency-Key`; a repeat after a network failure
 * or `idempotency.in_progress` keeps the key, a dry run has keys of its own. A secret is a
 * property only, emptied after an answer of the server to a real sending (not after
 * `idempotency.in_progress`). It checks no rights: the server answers.
 */
export class MailOperationForm extends I3cmElement {
  #schemaProp: unknown = null;
  #schema: Field[] = [];
  #schemaError: Error | null = null;
  #given: Raw = {};
  #raw: Raw = {};
  #invalid: Record<string, string> = {};
  #failure: unknown = null;
  #refusal: HTMLElement | null = null;
  #result: { dry: boolean; answer: unknown } | null = null;
  #busy = false;
  #asking = false;
  /** What waits for the answer to the question: `values =` and `reset()`. */
  #later: Array<() => void> = [];
  #idem: { submit: { what: string; key: string } | null; dry: { what: string; key: string } | null } = { submit: null, dry: null };
  #uid = `mof${++seq}`;
  #rows = new Map<string, Row>();
  #box: HTMLElement | null = null;
  #alert: HTMLElement | null = null;
  #roomLine: HTMLElement | null = null;
  #bar: HTMLElement | null = null;
  #note: HTMLElement | null = null;
  #view: ResultView | null = null;
  #shownFailure: unknown = undefined;
  #shownResult: unknown = undefined;
  #shownNote: string | null = null;
  #builtWith: unknown = null;
  /** The question before sending: true or false, or a Promise of it (awaited; a failure is no);
   *  the browser's confirm by default. */
  ask: (question: string) => boolean | Promise<boolean> = (q) => (typeof globalThis.confirm === "function" ? globalThis.confirm(q) : true);
  #mt: T | null = null;
  /** "Open" in the answer: called with the object id; without it the event goes on. */
  open: ((id: string) => void) | null = null;
  #save: unknown = null;

  /** The texts of the module of `operation` (labels, hints, options, the question, the form's own). */
  get mt(): T | null { return this.#mt; }
  set mt(fn: T | null) { this.#mt = typeof fn === "function" ? fn : null; if (this.#schemaError) this.#readSchema(); else this.#rebuild(); }
  /** The download of a file of the answer (the frame's), handed to the answer view. */
  get save(): unknown { return this.#save; }
  set save(fn: unknown) { this.#save = typeof fn === "function" ? fn : null; if (this.#view && this.#save) this.#view.save = this.#save; }
  get keep(): boolean { return this.hasAttribute("keep"); }
  get dryRunParam(): string | null { return this.getAttribute("dry-run-param") || null; }

  /** The fields, normalized. Set a list (or JSON) to replace the attribute `schema`; null goes back to it. */
  get schema(): Field[] { return this.#schema.map((f) => ({ ...f })); }
  set schema(v: unknown) { this.#schemaProp = v == null ? null : v; this.#readSchema(); }

  /** The values of the fields (secrets left out, picked fields as ids, the rest as typed). */
  get values(): Raw { return shownValues(this.#schema, this.#raw); }
  /** Fill the form: missing fields take their default, secrets are not taken. */
  set values(v: Raw) {
    // while the question before sending is open the fields stay as they are sent
    if (this.#asking) { this.#later.push(() => { this.values = v; }); return; }
    this.#given = v && typeof v === "object" ? { ...v } : {};
    if (!this.#box) this.#readSchema();
    this.#raw = startValues(this.#schema, this.#given);
    this.#putAll();
  }

  connectedCallback(): void {
    // the frame's element schedules its update when connected
    (I3cmElement.prototype as unknown as { connectedCallback?: () => void }).connectedCallback?.call(this);
    if (!this.#box) this.#readSchema();
    // put into the page after the frame wired it: the frame sets api and the texts
    if (!this.api) this.#request();
  }

  static get observedAttributes(): string[] { return ["operation"]; }
  /** Another operation: the texts of its module (the frame sets `mt` again). */
  attributeChangedCallback(name: string, old: string | null, now: string | null): void {
    if (name === "operation" && old !== now && this.isConnected) this.#request();
  }

  #request(): void { this.dispatchEvent(new CustomEvent("i3cm-operation-form", { bubbles: true, composed: true })); }

  override update(): void {
    // the texts came or changed: labels, hints and messages anew (the values stay)
    const texts = this.#mt ?? this.t;
    if (!this.#box) this.#readSchema();
    else if (this.#builtWith !== texts) { if (this.#schemaError) this.#readSchema(); else this.#rebuild(); }
    for (const r of this.#rows.values()) if (r.picker) Object.assign(r.picker, { api: this.api, t: this.#tx });
    if (this.#view) this.#view.api = this.api;
  }

  /** The texts of the stand-in and its picker: the module's. */
  #tx: T = (key, args) => ((this.#mt ?? this.t) as T)(key, args);

  /** A text of the module (labels, hints, options, the submit label, the question), else the fallback. */
  #mtext(key: string | null | undefined, fallback: string | null | undefined): string | null {
    if (key) {
      const s = this.#tx(key);
      if (s && s !== key) return s;
    }
    return fallback == null ? null : str(fallback);
  }

  /** A text of the form itself. */
  #ftext(key: string, fallback: string, args: Record<string, unknown> = {}): string {
    const s = this.#tx(key, args);
    if (s && s !== key) return s;
    return fallback.replace(/\{(\w+)\}/g, (_, k: string) => String(args[k] ?? ""));
  }

  #readSchema(): void {
    const raw = this.#schemaProp ?? this.getAttribute("schema") ?? [];
    this.#schemaError = null;
    try { this.#schema = readSchema(raw); }
    catch (e) {
      this.#schema = [];
      const why = e instanceof SchemaError && e.field != null ? ` (${e.field}: ${String(e.kind)})` : "";
      this.#schemaError = new LocalError("form.bad_schema", e instanceof SchemaError && e.field != null
        ? this.#ftext("mail-form-unknown-kind", "The schema of this form names an unknown kind of field.") + why
        : this.#ftext("mail-form-bad-schema", "The schema of this form is not JSON."));
    }
    if ((this.#failure as LocalError | null)?.error_id === "form.bad_schema") this.#failure = null;
    this.#raw = startValues(this.#schema, this.#given);
    this.#invalid = {};
    this.#rebuild();
  }

  /** Back to the start: the values set last over the defaults, no errors, no answer, no keys. */
  reset(): void {
    if (this.#asking) { this.#later.push(() => this.reset()); return; }
    this.#raw = startValues(this.#schema, this.#given);
    this.#invalid = {}; this.#failure = null; this.#refusal = null; this.#result = null; this.#idem = { submit: null, dry: null };
    this.#putAll();
    this.#sync();
  }

  /** Set the raw input of a field (what typing does). */
  setInput(name: string, value: unknown): void {
    const f = this.#schema.find((x) => x.name === name);
    if (!f) return;
    this.#raw[name] = f.kind === "boolean" ? value === true : Array.isArray(value) ? value : str(value);
    this.#put(name);
  }

  /** Send a dry run (`dry-run-param` true): nothing is written, the answer is shown. Without
   *  `dry-run-param` nothing is sent. */
  dryRun(): Promise<boolean> { return this.submit({ dryRun: true }); }

  /**
   * Send the operation. Resolves to true after success, false when nothing was sent or it failed.
   * Fields missing or malformed stop it (the focus goes to the first); a form without a usable
   * schema, operation or `api` fails (`failed`) without sending.
   */
  async submit({ dryRun = false }: { dryRun?: boolean } = {}): Promise<boolean> {
    if (this.#busy || this.#asking) return false;
    if (dryRun && !this.dryRunParam) return false;
    const schema = this.#schema;
    if (this.#schemaError) { this.#fail(this.#schemaError, dryRun); return false; }
    const name = splitOperation(this.getAttribute("operation"));
    if (!name) { this.#fail(new LocalError("form.no_operation", this.#ftext("mail-form-bad-operation", "This form names no operation.")), dryRun); return false; }
    const api = this.api as Api | undefined;
    if (typeof api !== "function") { this.#fail(new LocalError("form.no_api", this.#ftext("mail-form-no-api", "This form is not connected to the server.")), dryRun); return false; }
    const bad = checkValues(schema, this.#raw);
    if (Object.keys(bad).length) {
      this.#invalid = Object.fromEntries(Object.entries(bad).map(([k, why]) => [k, this.#why(why)]));
      this.#failure = null; this.#refusal = null;
      this.#sync();
      this.#focusFirst();
      return false;
    }
    const [ns, op] = name;
    const path = `/v1/modules/${encodeURIComponent(ns)}/ops/${encodeURIComponent(op)}`;
    // the body as it is now: what the question asks about is what is sent
    const body = JSON.stringify(operationBody(schema, this.#raw, this.dryRunParam, dryRun));
    if (!dryRun) {
      const key = this.getAttribute("data-confirm-label"), plain = this.getAttribute("confirm");
      const q = key || plain != null ? this.#mtext(key, plain) || key || plain : null;
      if (q) {
        // the question may be answered later (a dialog of the page): nothing else is sent meanwhile
        // the fields are locked, `values =` and `reset()` wait for the answer
        this.#asking = true;
        this.#sync();
        let yes = false;
        try { yes = !!(await this.ask(q)); } catch { yes = false; }
        this.#asking = false;
        const later = this.#later;
        this.#later = [];
        this.#sync();
        for (const run of later) run();
        if (!yes) return false;
      }
    }
    // a new key for each sending; the same only for the same sending again after no answer came
    const slot = dryRun ? "dry" : "submit", what = `${path}\n${body}`;
    const key = this.#idem[slot]?.what === what ? this.#idem[slot]!.key : freshKey();
    this.#idem[slot] = { what, key };
    this.#busy = true; this.#invalid = {}; this.#failure = null; this.#refusal = null; this.#result = null;
    this.#sync();
    let answer: unknown;
    try {
      const r = await api(path, { method: "POST", headers: { "Content-Type": "application/json", "X-I3cm-Request": "1", "Idempotency-Key": key }, body });
      const text = await r.text().catch(() => "");
      answer = {};
      if (text) { try { answer = JSON.parse(text); } catch { answer = text; } }
    } catch (e) {
      // an answer (a refusal): the key is spent, a secret of a real sending is emptied; no answer
      // (a network failure), or the same sending still running at the server
      // (`idempotency.in_progress`): it may be repeated with the same key and the secret
      const pending = keepsKey(e);
      if (!pending) { this.#idem[slot] = null; if (!dryRun) this.#clearSecrets(); }
      this.#busy = false;
      this.#fail(e, dryRun);
      return false;
    }
    this.#idem[slot] = null;
    this.#busy = false;
    if (!dryRun) {
      if (this.keep) this.#clearSecrets();
      else { this.#raw = startValues(schema, this.#given); this.#putAll(); }
    }
    this.#result = { dry: dryRun, answer };
    this.#sync();
    // the focus back on the button that sent (it was disabled while sending), unless the person
    // moved on meanwhile
    if (this.#focusLost()) this.#button(dryRun ? "dry-run" : "submit")?.focus();
    this.dispatchEvent(new CustomEvent(dryRun ? "dry-run" : "done", { detail: { result: answer }, bubbles: true, composed: true }));
    return true;
  }

  #why(why: Invalid): string {
    return why === "required" ? this.#ftext("mail-form-required", "Fill in this field.")
      : why === "number" ? this.#ftext("mail-form-not-a-number", "Enter a number.")
        : why === "date" ? this.#ftext("mail-form-not-a-date", "Enter a date (YYYY-MM-DD).")
          : this.#ftext("mail-form-not-an-option", "Choose one of the options.");
  }

  #fail(e: unknown, dryRun: boolean): void {
    this.#failure = e;
    const detail = formError(e);
    const at = detail.params.field;
    const field = typeof at === "string" && this.#schema.some((f) => f.name === at) ? at : null;
    this.#invalid = field ? { [field]: describe(e) } : {};
    this.#refusal = this.#protectedLine(e);
    this.#sync();
    // the focus on the field the refusal names, else on the line of the failure
    if (field) this.#focusFirst();
    else if (this.#focusLost()) this.#alert?.querySelector<HTMLElement>('[data-focus="failure"]')?.focus();
    this.dispatchEvent(new CustomEvent("failed", { detail: dryRun ? { error: detail, dryRun: true } : { error: detail }, bubbles: true, composed: true }));
  }

  /** Under a refusal `room.protected`: the line of the frame that names and links the room. */
  #protectedLine(e: unknown): HTMLElement | null {
    if (!(e instanceof ApiError) || e.error_id !== "room.protected") return null;
    const room = e.params?.room;
    if (typeof room !== "string" || !room) return null;
    const line = el("base-protected-by", { room, refusal: true }) as HTMLElement & { api?: unknown };
    line.api = this.api;
    return line;
  }

  /** Whether the focus is nowhere, on the page's body or inside the form: a sending may give it
   *  a place; one the person put elsewhere meanwhile stays. */
  #focusLost(): boolean {
    const doc = globalThis.document as Document | undefined;
    const root = (this.getRootNode?.() ?? doc) as (Document | ShadowRoot | undefined);
    const a = root?.activeElement ?? doc?.activeElement ?? null;
    return !a || a === doc?.body || this.contains(a);
  }

  /** The button of the bar with `data-focus` `key` (`submit`, `dry-run`). */
  #button(key: string): HTMLElement | null {
    for (const b of this.#bar?.children ?? []) if (b && typeof b === "object" && (b as HTMLElement).getAttribute("data-focus") === key) return b as HTMLElement;
    return null;
  }

  #clearSecrets(): void {
    for (const f of this.#schema) if (f.kind === "secret") { this.#raw[f.name] = ""; this.#put(f.name); }
  }

  #focusFirst(): void {
    const first = this.#schema.find((f) => this.#invalid[f.name]);
    const r = first ? this.#rows.get(first.name) : null;
    if (!r) return;
    const target = r.picker ? (r.picker.input ?? r.picker.querySelector<HTMLElement>("input")) : r.input ?? r.inputs?.[0];
    target?.focus();
  }

  // ---- DOM ------------------------------------------------------------------------------------

  /** Build the form anew (the schema or the texts changed); the values stay. */
  #rebuild(): void {
    this.#builtWith = this.#mt ?? this.t;
    this.#rows.clear();
    this.#alert = el("div", { class: "mail-opf-alert", role: "alert" });
    this.#roomLine = el("div", { class: "mail-opf-room" });
    const fields = this.#schema.map((f, i) => this.#field(f, i));
    const submitLabel = this.#mtext(this.getAttribute("submit-label-key"), this.getAttribute("submit-label")) || this.#ftext("mail-form-run", "Run");
    const press = (dry: boolean) => (ev: Event) => { ev.preventDefault?.(); void this.submit({ dryRun: dry }); };
    // a schema that cannot be shown offers no button: there is nothing to send
    this.#bar = el("div", { class: "mail-form-buttons", hidden: !!this.#schemaError },
      el("button", { type: "submit", class: "mail-submit", "data-focus": "submit", onclick: press(false) }, submitLabel),
      this.dryRunParam ? el("button", { type: "button", class: "mail-dry-run", "data-focus": "dry-run", onclick: press(true) }, this.#ftext("mail-form-dry-run", "Dry run")) : null);
    this.#note = el("div", { class: "mail-status", role: "status", "aria-live": "polite" });
    const view = this.#view = el("base-action-result") as ResultView;
    Object.assign(view, { api: this.api, mt: this.#mt ?? this.t });
    if (this.#save) view.save = this.#save;
    view.addEventListener("open", (ev: Event) => { if (!this.open) return; ev.stopPropagation?.(); this.open((ev as CustomEvent).detail); });
    this.#shownFailure = undefined; this.#shownResult = undefined; this.#shownNote = null;
    this.#box = el("form", { class: "mail-form", novalidate: true, "aria-busy": "false", onsubmit: press(false) },
      this.#alert, this.#roomLine, el("div", { class: "mail-opf-fields" }, fields), this.#bar, el("div", { class: "mail-opf-out" }, this.#note, view));
    this.replaceChildren(this.#box);
    this.#putAll();
    this.#sync();
  }

  #field(f: Field, i: number): HTMLElement {
    const id = `${this.#uid}-f${i}-${f.name.replace(/[^\w-]/g, "_")}`;
    const label = this.#mtext(f.labelKey, f.label) || f.name;
    const hint = this.#mtext(f.hintKey, f.hint);
    const row: Row = { f, root: el("div"), input: null, inputs: null, picker: null, err: el("div", { class: "mail-field-error", id: `${id}-err` }), hintId: hint ? `${id}-hint` : null };
    const set = (v: unknown) => { this.#raw[f.name] = v; if (this.#invalid[f.name]) { delete this.#invalid[f.name]; this.#sync(); } };
    const common = { id, class: "mail-input", "data-field": f.name, "data-focus": f.name, "aria-required": f.required ? "true" : null };
    const req = f.required ? el("span", { class: "mail-req", "aria-hidden": "true" }, " *") : null;
    let control: HTMLElement;
    switch (f.kind) {
      case "textarea": {
        const x = el("textarea", { ...common, rows: "4" }) as unknown as HTMLInputElement;
        x.addEventListener("input", () => set(x.value ?? ""));
        row.input = x; control = x as unknown as HTMLElement; break;
      }
      case "boolean": {
        const x = el("input", { id, type: "checkbox", "data-field": f.name, "data-focus": f.name }) as HTMLInputElement;
        x.addEventListener("change", () => set(!!x.checked));
        row.input = x;
        control = el("label", { class: "mail-check", for: id }, x, " ", label, req);
        break;
      }
      case "enum": {
        const options = f.options.map((o) => ({ value: o.value, label: this.#mtext(o.labelKey, o.label) || o.value }));
        if (f.multiple) {
          const boxes = options.map((o) => {
            const x = el("input", { type: "checkbox", value: o.value, "data-field": f.name, "data-focus": `${f.name}:${o.value}` }) as HTMLInputElement;
            x.value = o.value;
            x.addEventListener("change", () => set(boxes.filter((c) => c.checked).map((c) => c.value)));
            return x;
          });
          row.inputs = boxes;
          control = el("div", { class: "mail-choices" }, options.map((o, k) => el("label", { class: "mail-check" }, boxes[k], " ", o.label)));
        } else {
          const x = el("select", { ...common }, el("option", { value: "" }, this.#ftext("mail-form-none", "—")), options.map((o) => el("option", { value: o.value }, o.label))) as unknown as HTMLInputElement;
          x.addEventListener("change", () => set(x.value ?? ""));
          row.input = x; control = x as unknown as HTMLElement;
        }
        break;
      }
      case "principals":
      case "ref": {
        const p = el("mail-principal-picker", {
          multiple: f.multiple, "field-id": id, "data-field": f.name,
          include: f.kind === "principals" ? (f.include ?? ["person", "group"]).join(" ") : null,
          "ref-type": f.kind === "ref" ? f.refType ?? null : null,
        }) as Picker;
        // the entries with their names: a form built anew shows them without reading them again
        p.addEventListener("change", (ev: Event) => { if (ev?.target && ev.target !== p) return; set(p.chosen ?? []); });
        Object.assign(p, { api: this.api, t: this.#tx });
        row.picker = p; control = p;
        break;
      }
      default: {
        const type = f.kind === "secret" ? "password" : f.kind === "date" ? "date" : "text";
        const x = el("input", { ...common, type, inputmode: f.kind === "number" ? "decimal" : null, autocomplete: f.kind === "secret" ? "new-password" : null }) as HTMLInputElement;
        x.addEventListener("input", () => set(x.value ?? ""));
        row.input = x; control = x;
      }
    }
    const hintEl = hint ? el("div", { class: "mail-hint", id: `${id}-hint` }, hint) : null;
    row.root = f.kind === "enum" && f.multiple
      ? el("fieldset", { class: "mail-field mail-group", "data-field": f.name }, el("legend", {}, label, req), control, hintEl, row.err)
      : el("div", { class: "mail-field", "data-field": f.name },
        f.kind === "boolean" ? null : el("label", { id: `${id}-label`, for: id }, label, req), control, hintEl, row.err);
    this.#rows.set(f.name, row);
    return row.root;
  }

  #putAll(): void { for (const f of this.#schema) this.#put(f.name); }
  /** A value into its field, always as a property (a secret never stands in an attribute). */
  #put(name: string): void {
    const r = this.#rows.get(name), v = this.#raw[name];
    if (!r) return;
    if (r.picker) r.picker.value = ([] as unknown[]).concat(v ?? []);
    else if (r.inputs) { const on = new Set(([] as unknown[]).concat(v ?? [])); for (const c of r.inputs) c.checked = on.has(c.value); }
    else if (r.f.kind === "boolean" && r.input) r.input.checked = v === true;
    else if (r.input) r.input.value = str(v);
  }

  /** The state into the DOM: errors at their fields, the failure, busy, the answer. */
  #sync(): void {
    if (!this.#box) return;
    this.#box.setAttribute("aria-busy", this.#busy ? "true" : "false");
    // locked while sending and while the question before sending is open
    const locked = this.#busy || this.#asking;
    for (const [name, r] of this.#rows) {
      const msg = this.#invalid[name] ?? null;
      r.err.replaceChildren(msg ?? "");
      r.err.hidden = !msg;
      r.root.setAttribute("class", `${r.f.kind === "enum" && r.f.multiple ? "mail-field mail-group" : "mail-field"}${msg ? " mail-invalid" : ""}`);
      const described = [r.hintId, msg ? r.err.getAttribute("id") : null].filter(Boolean).join(" ") || null;
      for (const x of r.inputs ?? (r.input ? [r.input] : [])) {
        if (msg) x.setAttribute("aria-invalid", "true"); else x.removeAttribute("aria-invalid");
        if (described) x.setAttribute("aria-describedby", described); else x.removeAttribute("aria-describedby");
        if (locked) x.setAttribute("disabled", ""); else x.removeAttribute("disabled");
      }
      if (r.picker) Object.assign(r.picker, { invalid: !!msg, describedBy: described, disabled: locked });
    }
    for (const b of this.#bar?.children ?? []) if (b && typeof b === "object") { if (locked) (b as HTMLElement).setAttribute("disabled", ""); else (b as HTMLElement).removeAttribute("disabled"); }
    // the live regions change only when what they say changed: a message is not announced again
    const e = this.#failure ?? this.#schemaError;
    if (this.#alert && this.#shownFailure !== e) {
      this.#shownFailure = e;
      const hint = e instanceof ApiError && e.hint ? el("p", { class: "mail-hint" }, e.hint) : null;
      this.#alert.replaceChildren(e ? el("div", { class: "mail-error", "data-focus": "failure", tabindex: "-1" }, el("p", {}, describe(e)), hint) : "");
    }
    this.#roomLine?.replaceChildren(this.#refusal ?? "");
    const res = this.#result;
    const note = this.#busy ? this.#ftext("mail-form-sending", "Sending…") : res?.dry ? this.#ftext("mail-form-dry-done", "Dry run: nothing was written.") : "";
    if (this.#note && this.#shownNote !== note) { this.#shownNote = note; this.#note.replaceChildren(note); }
    if (this.#view && this.#shownResult !== res) { this.#shownResult = res; this.#view.result = res ? res.answer : null; }
  }
}

