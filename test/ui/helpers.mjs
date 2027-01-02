// Shared setup of the component tests: the frame's minimal DOM (ui/lib/testing.js of the frame
// named by I3CM_FRAME_UI), a fake api that records every call, the module's English texts, and
// what that DOM lacks for this module (events with a target, the text of a subtree, focus).
import path from "node:path";
import { readFileSync } from "node:fs";
import { pathToFileURL, fileURLToPath } from "node:url";

const ui = process.env.I3CM_FRAME_UI;
// without the frame the tests fail instead of being skipped: the CI must run them
if (!ui) throw new Error("set I3CM_FRAME_UI to the frame's ui/ directory (the kernel's ui/)");

const { installDom, settle } = await import(pathToFileURL(path.join(ui, "lib", "testing.js")).href);
installDom();
globalThis.location ??= { hash: "" };
// focus: the element that called focus() is the document's active element
{
  let proto = Object.getPrototypeOf(document.createElement("div"));
  while (proto && !Object.hasOwn(proto, "getAttribute")) proto = Object.getPrototypeOf(proto);
  proto.focus ??= function focus() { document.activeElement = this; };
}

const { translator, ApiError, apiPath } = await import("@i3cm/ui");
// the components: mail.ts defines every tag once
await import("../../i3cm/ui/mail.ts");

const root = fileURLToPath(new URL("../..", import.meta.url));
const en = readFileSync(path.join(root, "i3cm/i18n/en.ftl"), "utf8");
export const t = translator({ en }, "en");
export { ApiError, settle };

/** An object id for tests (a UUID). */
export const uid = (n) => `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

/**
 * A fake api: `handler({method, path, headers, body})` answers `{status?, body?, headers?}` or
 * undefined (404 object.not_found). Status >= 400 rejects with ApiError. `api.calls` records calls;
 * a JSON body is parsed, any other body kept as it is. Every path goes through the frame's own
 * check of API paths first (a single leading slash, no other host), as the real api does.
 */
export function fakeApi(handler) {
  const calls = [];
  const api = async (p, init = {}) => {
    apiPath(p);
    let body = init.body;
    if (typeof body === "string") { try { body = JSON.parse(body); } catch { /* raw */ } }
    const req = { method: (init.method ?? "GET").toUpperCase(), path: p, headers: init.headers ?? {}, body };
    calls.push(req);
    const r = (await handler(req)) ?? { status: 404, body: { error_id: "object.not_found", description: "no such object" } };
    const status = r.status ?? 200;
    if (status >= 400) throw new ApiError(status, r.body ?? {});
    const text = r.body === undefined ? "" : typeof r.body === "string" ? r.body : JSON.stringify(r.body);
    const headers = new Map(Object.entries(r.headers ?? {}));
    return { ok: true, status, headers: { get: (k) => headers.get(k) ?? null }, json: async () => JSON.parse(text), text: async () => text, blob: async () => new Blob([text]) };
  };
  api.calls = calls;
  return api;
}

/** Create a component, put it into the document and give it the frame's properties. */
export async function mount(tag, { api, context = null, attrs = {} } = {}) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  document.connect(e);
  Object.assign(e, { api, context, lang: "en", theme: "light", t });
  await flush();
  return e;
}

/** Let queued updates and pending calls run. */
export async function flush(n = 12) {
  for (let i = 0; i < n; i++) await settle();
}

/** Every element below e (depth first). */
export function walk(e, out = []) {
  for (const k of e.children ?? []) if (k && typeof k === "object") { out.push(k); walk(k, out); }
  return out;
}

/** The text of a subtree as it is now. */
export function textOf(e) {
  return (e.children ?? []).map((k) => (k && typeof k === "object" ? textOf(k) : String(k))).join("");
}

const classes = (e) => (e.getAttribute?.("class") ?? "").split(/\s+/);
/** The elements below e with a class. */
export const byClass = (e, cls) => walk(e).filter((x) => classes(x).includes(cls));
/** The elements below e with a tag. */
export const byTag = (e, tag) => walk(e).filter((x) => x.localName === tag);

/** Fire an event on an element: `target` (value, checked) is set on it, its listeners get `{type, target}`. */
export async function fire(e, type, target = {}) {
  // what the person changed lands on the element, as in a browser (value, checked)
  Object.assign(e, target);
  e.dispatchEvent({ type, target: e });
  await flush();
}
export const click = (e) => fire(e, "click");
