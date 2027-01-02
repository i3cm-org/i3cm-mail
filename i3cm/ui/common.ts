// Helpers the pages of the module share: calls with an idempotency key, the parts of an object,
// error views with the line of a protecting room, and the texts with a fallback.
import { ApiError, el, type Api } from "@i3cm/ui";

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

/** POST a JSON body with a new idempotency key; the answer as JSON (`{}` for an empty body). */
export async function postJson(api: Api, path: string, body: unknown): Promise<unknown> {
  const r = await api(path, {
    method: "POST",
    headers: { "Content-Type": "application/json", "Idempotency-Key": newKey() },
    body: JSON.stringify(body),
  });
  const s = await r.text();
  return s ? JSON.parse(s) : {};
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
