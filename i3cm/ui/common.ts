// Helpers the pages of the module share: calls with an idempotency key, the parts of an object,
// error views with the line of a protecting room, and the texts with a fallback.
import { ApiError, el, type Api } from "@i3cm/ui";
import { keepsKey } from "./operation-form.ts";

/** The module's texts: t(key, args). */
export type T = (key: string, args?: Record<string, unknown>) => string;

/** An object as `GET /v1/objects/{id}` and `POST /v1/objects/batch` answer it (the fields read here). */
export interface Obj {
  id?: unknown;
  _version?: unknown;
  protectedBy?: unknown;
  room?: unknown;
  rooms?: unknown;
  placements?: unknown;
  parts?: Array<{ type?: string; attributes?: Record<string, unknown> }>;
  _may?: { write?: unknown; writeTypes?: Record<string, unknown> };
}

/** The attributes of one type part of an object (empty without it). */
export function attrsOf(o: Obj | null | undefined, type: string): Record<string, unknown> {
  return o?.parts?.find((p) => p.type === type)?.attributes ?? {};
}

/** A text of the module; where it has none, the English fallback (with `{name}` filled in). */
export function text(t: T, key: string, fallback: string, args: Record<string, unknown> = {}): string {
  const s = t(key, args);
  if (s && s !== key) return s;
  return fallback.replace(/\{(\w+)\}/g, (_, k: string) => String(args[k] ?? ""));
}

/** A fresh key for `Idempotency-Key`: one per call, never reused. */
export function newKey(): string {
  const c = globalThis.crypto;
  if (c && typeof c.randomUUID === "function") return c.randomUUID();
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}

/** POST a JSON body with an idempotency key (a new one unless given); the answer as JSON (`{}`
 *  for an empty body). */
export async function postJson(api: Api, path: string, body: unknown, key: string = newKey()): Promise<unknown> {
  const r = await api(path, {
    method: "POST",
    headers: { "Content-Type": "application/json", "Idempotency-Key": key },
    body: JSON.stringify(body),
  });
  const s = await r.text();
  return s ? JSON.parse(s) : {};
}

/**
 * Keys that outlive a sending without an answer: the same request sent again after a network
 * failure goes with the same `Idempotency-Key`, so the server runs it at most once; any answer,
 * a success or a refusal, spends the key, and the next request gets a new one (a `busy` answer
 * is not replayed when the call is made again).
 */
export class RetryKeys {
  /** The one request without an answer yet, with its key; any other request drops it. */
  #open: { what: string; key: string } | null = null;

  async post(api: Api, path: string, body: unknown): Promise<unknown> {
    const what = `${path}\n${JSON.stringify(body)}`;
    const key = this.#open?.what === what ? this.#open.key : newKey();
    this.#open = { what, key };
    try {
      const answer = await postJson(api, path, body, key);
      if (this.#open?.key === key) this.#open = null;
      return answer;
    } catch (e) {
      // any answer spends the key, as the frame's operation form does; a network failure,
      // `idempotency.in_progress` and a gateway's 502/503/504 without an error id keep it
      const pending = keepsKey(e);
      if (!pending && this.#open?.key === key) this.#open = null;
      throw e;
    }
  }

  /** Call an operation of the module with a key kept across a network failure. */
  operation(api: Api, op: string, params: unknown): Promise<unknown> {
    return this.post(api, `/v1/modules/mail/ops/${encodeURIComponent(op)}`, params);
  }
}

/** Call an operation of the module: `POST /v1/modules/mail/ops/<op>`. */
export function operation(api: Api, op: string, params: unknown): Promise<unknown> {
  return postJson(api, `/v1/modules/mail/ops/${encodeURIComponent(op)}`, params);
}

/** GET a path; the answer as JSON. */
export async function getJson(api: Api, path: string): Promise<unknown> {
  return (await api(path)).json();
}

/** The text of a failure: `description` of an ApiError, else the message. */
export function describe(e: unknown): string {
  if (e instanceof ApiError) return e.description ?? e.error_id ?? e.message;
  if (e instanceof Error) return e.message;
  return String(e);
}

/**
 * A failure as shown in a page: its description and hint and, under a refusal `room.protected`,
 * the frame's line that names and links the protecting room (`<base-protected-by refusal>`).
 */
export function errorView(e: unknown, api: Api | undefined): HTMLElement {
  const hint = e instanceof ApiError && e.hint ? el("p", { class: "mail-hint" }, e.hint) : null;
  return el("div", { class: "mail-error", role: "alert" }, el("p", {}, describe(e)), hint, protectedRefusal(e, api));
}

/** The line of the protecting room under a refusal `room.protected`, or null. */
export function protectedRefusal(e: unknown, api: Api | undefined): HTMLElement | null {
  if (!(e instanceof ApiError) || e.error_id !== "room.protected" || !api) return null;
  const room = e.params?.room;
  if (typeof room !== "string" || !room) return null;
  const line = el("base-protected-by", { room, refusal: true }) as HTMLElement & { api?: Api };
  line.api = api;
  return line;
}

/** The line of an object kept from being written by a protected room, or null. */
export function protectedLine(room: unknown, api: Api | undefined): HTMLElement | null {
  if (typeof room !== "string" || !room || !api) return null;
  const line = el("base-protected-by", { room }) as HTMLElement & { api?: Api };
  line.api = api;
  return line;
}

/** Whether a value is an object id (a UUID). */
export const isId = (v: unknown): v is string =>
  typeof v === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(v);

/** Yes or no in the person's language. */
export function yesNo(t: T, v: boolean): string {
  return v ? text(t, "mail-ui-yes", "yes") : text(t, "mail-ui-no", "no");
}

/** The style of the module's pages, once in the code: each page puts it first into itself. */
export const PAGE_CSS =
  "mail-mailboxes, mail-stock, mail-my-mailbox, mail-letterheads { display: block; padding: 12px; max-width: 64em; }" +
  "mail-work { display: block; padding: 12px; }" +
  ".mail-work-grid { display: grid; grid-template-columns: minmax(10em, 16em) 1fr; gap: 16px; align-items: start; }" +
  "@media (max-width: 40em) { .mail-work-grid { grid-template-columns: 1fr; } }" +
  ".mail-work-box-list { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 4px; }" +
  ".mail-work-box { text-align: left; width: 100%; }" +
  ".mail-work-box[aria-current=\"true\"], .mail-work-row[aria-current=\"true\"] { font-weight: 600; }" +
  ".mail-work-account { display: block; font-size: smaller; }" +
  ".mail-work-open { background: none; border: none; padding: 0; color: inherit; text-align: left; cursor: pointer; text-decoration: underline; }" +
  ".mail-work-read { margin-top: 16px; border-top: 1px solid var(--colorNeutralStroke2, #e0e0e0); }" +
  ".mail-work-body { max-width: 48em; overflow-wrap: anywhere; }" +
  "pre.mail-work-body, .mail-work-md pre { white-space: pre-wrap; }" +
  ".mail-compose-box { border: 1px solid var(--colorNeutralStroke2, #e0e0e0); padding: 8px 12px; margin: 8px 0; }" +
  ".mail-toolbar, .mail-form-buttons, .mail-run-buttons, .mail-actions { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin: 8px 0; }" +
  ".mail-field { display: flex; flex-direction: column; gap: 2px; margin: 6px 0; }" +
  ".mail-field input[type=\"text\"], .mail-field input[type=\"number\"], .mail-field input[type=\"password\"], .mail-field input[type=\"search\"], .mail-field select, .mail-field textarea { max-width: 32em; }" +
  ".mail-chosen, .mail-hits { list-style: none; padding: 0; margin: 2px 0; display: flex; flex-wrap: wrap; gap: 4px; }" +
  ".mail-facts { display: grid; grid-template-columns: max-content 1fr; gap: 2px 12px; }" +
  ".mail-sums, .mail-rows { border-collapse: collapse; }" +
  ".mail-sums th, .mail-sums td, .mail-rows th, .mail-rows td { text-align: left; padding: 2px 8px; border-bottom: 1px solid var(--colorNeutralStroke2, #e0e0e0); }" +
  ".mail-status, .mail-hint { color: var(--colorNeutralForeground2, #616161); }" +
  ".mail-work-direction { font-size: 0.85em; color: var(--colorNeutralForeground2, #616161); }" +
  ".mail-error { color: var(--colorPaletteRedForeground1, #b10e1c); }" +
  ".mail-answers pre, .mail-first-failure pre { white-space: pre-wrap; max-height: 16em; overflow: auto; }";

/** A style element with the pages' style (`PAGE_CSS`). */
export function pageStyle(): HTMLElement {
  return el("style", {}, PAGE_CSS);
}
