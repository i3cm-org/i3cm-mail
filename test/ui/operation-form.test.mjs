// <mail-operation-form> and <mail-principal-picker>, against a fake of the server.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ApiError, byClass, byTag, click, fakeApi, fire, flush, mount, textOf, uid, walk } from "./helpers.mjs";

const SCHEMA = [
  { name: "name", label: "Name", kind: "text", required: true },
  { name: "note", label: "Note", kind: "textarea" },
  { name: "count", label: "Count", kind: "number" },
  { name: "on", label: "On", kind: "boolean" },
  { name: "fetch", label: "Fetch", kind: "boolean", default: true },
  { name: "mode", label: "Mode", kind: "enum", options: [{ value: "a", label: "A" }, { value: "b", labelKey: "mail-Mailbox-smtpSecurity-tls" }] },
  { name: "who", label: "Who", kind: "principals", multiple: true, include: ["person", "group", "drone"] },
  { name: "room", label: "Room", kind: "ref", refType: "base:Room" },
  { name: "password", label: "Password", kind: "secret" },
  { name: "day", label: "Day", kind: "date" },
];

const calls = (api) => api.calls.filter((c) => c.method === "POST" && c.path.startsWith("/v1/modules/"));
const field = (e, name) => walk(e).find((x) => x.getAttribute?.("data-field") === name);
const input = (e, name) => walk(field(e, name)).find((x) => ["input", "textarea", "select"].includes(x.localName));
const type = (e, name, value) => fire(input(e, name), "input", { value });
const ok = (req) => (req.method === "POST" ? { body: {} } : undefined);

async function form(handler, attrs = { operation: "mail:createMailbox" }, schema = SCHEMA) {
  const api = fakeApi(handler);
  const e = await mount("mail-operation-form", { api, attrs });
  e.schema = schema;
  await flush();
  return { api, e };
}

test("only fields with a value go, booleans always, numbers as numbers, one new key per sending", async () => {
  const { api, e } = await form((req) => (req.path === "/v1/modules/mail/ops/createMailbox" ? { body: { mailbox: uid(1) } } : undefined));
  let got = null;
  e.addEventListener("done", (ev) => { got = ev.detail; });
  await type(e, "name", "  Office ");
  await type(e, "count", "1,5");
  await click(byClass(e, "mail-submit")[0]);
  await type(e, "name", "Office");
  await click(byClass(e, "mail-submit")[0]);
  const c = calls(api);
  assert.equal(c.length, 2);
  assert.deepEqual(c[0].body, { name: "Office", count: 1.5, on: false, fetch: true });
  assert.equal(c[0].headers["X-I3cm-Request"], "1");
  assert.ok(c[0].headers["Idempotency-Key"]);
  assert.notEqual(c[0].headers["Idempotency-Key"], c[1].headers["Idempotency-Key"]);
  assert.deepEqual(got, { result: { mailbox: uid(1) } });
  // the answer is shown under the buttons by the frame's answer view
  assert.deepEqual(byTag(e, "base-action-result")[0].result, { mailbox: uid(1) });
  // after success the fields are empty again (no keep)
  assert.equal(input(e, "name").value, "");
});

test("keep: the fields stay after success", async () => {
  const { e } = await form(ok, { operation: "mail:x", keep: "" });
  await type(e, "name", "Office");
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(input(e, "name").value, "Office");
});

test("a required field that is empty, no number or a value outside the options stop the sending", async () => {
  const { api, e } = await form(ok);
  await type(e, "count", "twelve");
  e.setInput("mode", "c");
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(calls(api).length, 0);
  assert.equal(input(e, "name").getAttribute("aria-invalid"), "true");
  assert.match(textOf(field(e, "name")), /Required\./);
  assert.match(textOf(field(e, "count")), /Not a number\./);
  assert.match(textOf(field(e, "mode")), /Not one of the choices\./);
  assert.equal(document.activeElement, input(e, "name"));
  assert.match(input(e, "name").getAttribute("aria-describedby"), /-error/);
});

test("the operation may be written ns/op", async () => {
  const { api, e } = await form(() => ({ body: { ok: 1 } }), { operation: "mail/prepareStock" }, [{ name: "limit", kind: "number" }]);
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(calls(api)[0].path, "/v1/modules/mail/ops/prepareStock");
});

test("values fill the fields and take the defaults for the others; picked fields come as ids", async () => {
  const P = uid(2), G = uid(3), D = uid(4), R = uid(5);
  const { api, e } = await form((req) => {
    if (req.path === `/v1/objects/${P}`) return { body: { id: P, types: [{ type: "base:PersonAccount", displayName: "Anna" }] } };
    if (req.path.startsWith("/v1/types/base%3APersonAccount/objects?q=an&prefix=true&seats=false")) return { body: [{ id: P, displayName: "Anna" }] };
    if (req.path.startsWith("/v1/types/base%3AGroup/objects?q=an&prefix=true&seats=false")) return { body: [{ id: G, displayName: "Analysts" }] };
    if (req.path.startsWith("/v1/types/base%3ADroneAccount/objects?q=an&prefix=true&seats=false")) return { body: [{ id: D, displayName: "Fetcher" }] };
    if (req.path.startsWith("/v1/types/base%3ARoom/objects?q=ma&prefix=true")) return { body: [{ id: R, displayName: "mail" }] };
    return ok(req);
  });
  e.values = { name: "Box", mode: "b", on: true, who: [P], password: "never" };
  await flush();
  assert.equal(input(e, "name").value, "Box");
  assert.equal(input(e, "password").value, "");
  assert.deepEqual(e.values, { name: "Box", on: true, fetch: true, mode: "b", who: [P] });
  // the preset id shows its name, read from the object
  const who = byTag(e, "mail-principal-picker")[0];
  assert.match(textOf(who), /Anna/);
  assert.doesNotMatch(textOf(who), new RegExp(P));
  await type(e, "who", "an");
  assert.deepEqual(byClass(who, "mail-choose").map(textOf), ["Anna", "Analysts", "Fetcher"]);
  await click(byClass(who, "mail-choose")[1]);
  await type(e, "room", "ma");
  await click(byClass(byTag(e, "mail-principal-picker")[1], "mail-choose")[0]);
  await click(byClass(e, "mail-submit")[0]);
  assert.deepEqual(calls(api)[0].body, { name: "Box", on: true, fetch: true, mode: "b", who: [P, G], room: R });
});

test("the picker: include, ref-type, value as ids, change, one letter asks nothing", async () => {
  const seen = [];
  const X = uid(7);
  const api = fakeApi((req) => { seen.push(req.path.split("?")[0]); return { body: [{ id: X, displayName: "Xena" }] }; });
  const p = await mount("mail-principal-picker", { api, attrs: { multiple: "" } });
  await fire(byClass(p, "mail-pick-search")[0], "input", { value: "x" });
  assert.equal(seen.length, 0);
  await fire(byClass(p, "mail-pick-search")[0], "input", { value: "xe" });
  assert.deepEqual(seen, ["/v1/types/base%3APersonAccount/objects", "/v1/types/base%3AGroup/objects"]);
  let changed = null;
  p.addEventListener("change", (ev) => { changed = ev.detail; });
  await click(byClass(p, "mail-choose")[0]);
  assert.deepEqual(changed, { value: [X] });
  assert.deepEqual(p.value, [X]);
  await click(byClass(p, "mail-unchoose")[0]);
  assert.deepEqual(changed, { value: [] });
  const r = await mount("mail-principal-picker", { api, attrs: { "ref-type": "base:Room" } });
  seen.length = 0;
  await fire(byClass(r, "mail-pick-search")[0], "input", { value: "ro" });
  assert.deepEqual(seen, ["/v1/types/base%3ARoom/objects"]);
});

test("a secret is emptied after any answer of the server, kept with the key after a network failure", async () => {
  let mode = "network";
  const { api, e } = await form((req) => {
    if (req.method !== "POST") return undefined;
    if (mode === "network") throw new TypeError("Failed to fetch");
    if (mode === "refused") return { status: 400, body: { error_id: "mail.bad_params", description: "bad" } };
    return { body: {} };
  });
  await type(e, "name", "Box");
  await type(e, "password", "s3cret");
  assert.equal(e.values.password, undefined);
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(input(e, "password").value, "s3cret");
  mode = "ok";
  await click(byClass(e, "mail-submit")[0]);
  const c = calls(api);
  assert.equal(c[1].headers["Idempotency-Key"], c[0].headers["Idempotency-Key"], "the repeat keeps the key");
  assert.equal(c[1].body.password, "s3cret");
  // refused: emptied as well
  await type(e, "name", "Box");
  await type(e, "password", "again");
  mode = "refused";
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(input(e, "password").value, "");
  assert.notEqual(calls(api)[2].headers["Idempotency-Key"], c[0].headers["Idempotency-Key"]);
});

test("the dry run: dry-run, no question, the fields and the secret stay; the plain run sends false", async () => {
  const { api, e } = await form(() => ({ body: { dryRun: true } }), { operation: "mail:freezeStock", "dry-run-param": "dryRun", confirm: "Really?" });
  const asked = [];
  e.ask = (q) => { asked.push(q); return true; };
  const events = [];
  for (const k of ["done", "dry-run"]) e.addEventListener(k, (ev) => events.push([k, ev.detail]));
  await type(e, "name", "Box");
  await type(e, "password", "pw");
  await e.dryRun();
  await flush();
  assert.equal(calls(api)[0].body.dryRun, true);
  assert.deepEqual(events, [["dry-run", { result: { dryRun: true } }]]);
  assert.deepEqual(asked, []);
  assert.equal(input(e, "password").value, "pw");
  assert.equal(input(e, "name").value, "Box");
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(calls(api)[1].body.dryRun, false);
  assert.deepEqual(asked, ["Really?"]);
  // a failed dry run says so
  const { e: f } = await form(() => ({ status: 403, body: { error_id: "rights.denied", description: "no" } }), { operation: "mail:freezeStock", "dry-run-param": "dryRun" }, [{ name: "limit", kind: "number" }]);
  let failed = null;
  f.addEventListener("failed", (ev) => { failed = ev.detail; });
  await click(byClass(f, "mail-dry-run")[0]);
  assert.deepEqual(failed, { error: { id: "rights.denied", params: {}, hint: null }, dryRun: true });
  // without the attribute there is no such button
  const { e: g } = await form(ok);
  assert.equal(byClass(g, "mail-dry-run").length, 0);
});

test("confirm and data-confirm-label ask through ask(); no sends nothing", async () => {
  const { api, e } = await form(ok, { operation: "mail:x", confirm: "Really?" }, [{ name: "limit", kind: "number" }]);
  const asked = [];
  let answer = false;
  e.ask = (q) => { asked.push(q); return answer; };
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(calls(api).length, 0);
  answer = true;
  await click(byClass(e, "mail-submit")[0]);
  assert.equal(calls(api).length, 1);
  const { e: f } = await form(ok, { operation: "mail:x", confirm: "fallback", "data-confirm-label": "mail-ui-create-mailbox" }, [{ name: "limit", kind: "number" }]);
  const q = [];
  f.ask = (x) => { q.push(x); return false; };
  await click(byClass(f, "mail-submit")[0]);
  assert.deepEqual(q, ["Create mailbox"]);
});

test("a refusal is shown with its hint, at the field it names, and fires failed; room.protected links the room", async () => {
  const ROOM = uid(9);
  const { e } = await form(() => ({ status: 409, body: { error_id: "room.protected", description: "the room is write-protected", hint: "lift the protection", params: { room: ROOM, field: "count" } } }));
  let got = null;
  e.addEventListener("failed", (ev) => { got = ev.detail; });
  await type(e, "name", "Box");
  await click(byClass(e, "mail-submit")[0]);
  assert.match(textOf(e), /lift the protection/);
  assert.match(textOf(field(e, "count")), /the room is write-protected/);
  assert.equal(document.activeElement, input(e, "count"));
  assert.deepEqual(got, { error: { id: "room.protected", params: { room: ROOM, field: "count" }, hint: "lift the protection" } });
  const line = byTag(e, "base-protected-by")[0];
  assert.equal(line.getAttribute("room"), ROOM);
  assert.ok(line.hasAttribute("refusal"));
  assert.ok(line.api);
  assert.ok(new ApiError(409, {}) instanceof Error);
});

test("a schema attribute that is no JSON shows an error; labels come from the module's texts", async () => {
  const api = fakeApi(ok);
  const bad = await mount("mail-operation-form", { api, attrs: { operation: "mail:x", schema: "[{nope" } });
  assert.match(textOf(bad), /schema is not readable/);
  const e = await mount("mail-operation-form", {
    api, attrs: { operation: "mail:x", "submit-label-key": "mail-ui-create-mailbox", schema: JSON.stringify([{ name: "limit", labelKey: "mail-ui-field-limit", kind: "number" }]) },
  });
  assert.match(textOf(e), /Items per call/);
  assert.equal(textOf(byClass(e, "mail-submit")[0]), "Create mailbox");
  await type(e, "limit", "5");
  await click(byClass(e, "mail-submit")[0]);
  assert.deepEqual(api.calls[0].body, { limit: 5 });
});

test("an enum with multiple is a list of checkboxes and goes as a list", async () => {
  const { api, e } = await form(ok, { operation: "mail:x" }, [{ name: "kinds", kind: "enum", multiple: true, options: [{ value: "a" }, { value: "b" }] }]);
  const boxes = walk(field(e, "kinds")).filter((x) => x.localName === "input");
  await fire(boxes[1], "change", { checked: true });
  await click(byClass(e, "mail-submit")[0]);
  assert.deepEqual(calls(api)[0].body, { kinds: ["b"] });
});

test("reset goes back to the values set last", async () => {
  const { e } = await form(ok);
  e.values = { name: "Preset" };
  await type(e, "name", "Typed");
  e.reset();
  assert.equal(input(e, "name").value, "Preset");
});

test("a secret never stands in the DOM as an attribute", async () => {
  const { e } = await form(() => { throw new TypeError("Failed to fetch"); });
  await type(e, "name", "Box");
  await type(e, "password", "s3cret");
  await click(byClass(e, "mail-submit")[0]);
  const pw = input(e, "password");
  assert.equal(pw.value, "s3cret");
  assert.equal(pw.getAttribute("value"), null);
  for (const x of walk(e)) for (const [, v] of x.attributes ?? []) assert.doesNotMatch(String(v), /s3cret/);
});

test("ask may answer a Promise: awaited, a failure counts as no, nothing else is sent meanwhile", async () => {
  const { api, e } = await form(ok, { operation: "mail:x", confirm: "Really?" }, [{ name: "limit", kind: "number" }]);
  let answer = null;
  e.ask = () => new Promise((r) => { answer = r; });
  const first = e.submit();
  await flush();
  assert.equal(await e.submit(), null, "a second sending while the question is open");
  answer(true);
  await first;
  assert.equal(calls(api).length, 1);
  e.ask = async () => { throw new Error("closed"); };
  await e.submit();
  assert.equal(calls(api).length, 1);
});

test("dryRun() without dry-run-param sends nothing; a dry run in between keeps the key of the repeat", async () => {
  const { api: a0, e: plain } = await form(ok);
  await type(plain, "name", "Box");
  assert.equal(await plain.dryRun(), null);
  assert.equal(calls(a0).length, 0);
  let down = true;
  const { api, e } = await form((req) => {
    if (req.method !== "POST") return undefined;
    if (down && req.body.dryRun === false) throw new TypeError("Failed to fetch");
    return { body: {} };
  }, { operation: "mail:freezeStock", "dry-run-param": "dryRun" }, [{ name: "limit", kind: "number" }]);
  await click(byClass(e, "mail-submit")[0]);
  await e.dryRun();
  down = false;
  await click(byClass(e, "mail-submit")[0]);
  const c = calls(api);
  assert.equal(c.length, 3);
  assert.equal(c[2].headers["Idempotency-Key"], c[0].headers["Idempotency-Key"]);
  assert.notEqual(c[1].headers["Idempotency-Key"], c[0].headers["Idempotency-Key"]);
});

test("the picker: a value set twice while its name is read still shows the name; a late search answer stays closed", async () => {
  const P = uid(21);
  let hold = null;
  const api = fakeApi(async (req) => {
    if (req.path === `/v1/objects/${P}`) { await new Promise((r) => { hold = r; }); return { body: { id: P, types: [{ displayName: "Paula" }] } }; }
    return { body: [{ id: uid(22), displayName: "Late" }] };
  });
  const p = await mount("mail-principal-picker", { api, attrs: { multiple: "" } });
  p.value = [P];
  await flush();
  p.value = [P];
  hold();
  await flush();
  assert.match(textOf(p), /Paula/);
  const late = p.search("la");
  p.choose({ id: uid(23), name: "Chosen" });
  await late;
  assert.equal(byClass(p, "mail-choose").length, 0);
});
