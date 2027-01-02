// The pages of the module: mailboxes, stock, my mailbox and letterheads, against a fake server.
import { test } from "node:test";
import assert from "node:assert/strict";
import { byClass, byTag, click, fakeApi, fire, flush, mount, textOf, uid, walk } from "./helpers.mjs";
// after helpers.mjs installed the DOM: the components extend the frame's element class
const { addAnswer, emptyTotals, firstParams, limitOf, madeProgress, nextParams, RUNS, sumRows } = await import("../../i3cm/ui/stock.ts");
const { CREATE_MAILBOX_SCHEMA, rowOf } = await import("../../i3cm/ui/mailboxes.ts");

const MB = uid(11), MB2 = uid(12), ROOM = uid(13), PROT = uid(14);
const mailbox = (id, attrs, extra = {}) => ({ id, _version: 3, parts: [{ type: "mail:Mailbox", attributes: attrs }], ...extra });
const batch = (objects) => (req) => ({ body: { objects: req.body.ids.map((i) => objects[i]).filter(Boolean), missing: [] } });

function mailboxServer({ order } = {}) {
  const objects = {
    [MB]: mailbox(MB, { name: "Office", server: "imap.example.org", account: "office@example.org", depositWithPassword: true }, { protectedBy: PROT }),
    [MB2]: mailbox(MB2, { name: "Sales", server: "imap.example.org", account: "sales@example.org", fetch: false, access: "davmail", connection: uid(15) }),
  };
  return fakeApi((req) => {
    if (req.method === "GET" && req.path.startsWith("/v1/types/mail%3AMailbox/objects?limit=")) {
      return { body: req.path.includes("&q=sal") ? [{ id: MB2 }] : [{ id: MB }, { id: MB2 }] };
    }
    if (req.method === "POST" && req.path === "/v1/objects/batch") return batch(objects)(req);
    if (req.method === "GET" && req.path === `/v1/objects/${MB}`) return { body: objects[MB] };
    if (req.method === "GET" && req.path === `/v1/objects/${MB}/ends/room?limit=1`) return { body: [{ id: ROOM, displayName: "Room Office" }] };
    if (req.method === "POST" && req.path === "/v1/orders") return order(req);
    if (req.method === "POST" && req.path === "/v1/modules/mail/ops/createMailbox") return { body: { mailbox: MB, room: ROOM } };
    return undefined;
  });
}

test("mailboxes: the list shows name, access, server and account, the switches and the protection; search asks q", async () => {
  const api = mailboxServer();
  const e = await mount("mail-mailboxes", { api });
  const list = byTag(e, "base-list-view")[0];
  const page = await list.source(0, 50, null);
  assert.equal(page.next, null);
  assert.deepEqual(page.items.map((i) => [i.displayName, i.secondary, i.badge]), [
    ["Office", "imap-password · imap.example.org / office@example.org", "fetch: yes · deposit with password: yes · connection: no · write-protected"],
    ["Sales", "davmail · imap.example.org / sales@example.org", "fetch: no · deposit with password: no · connection: yes"],
  ]);
  // a full page names the last id as the next one
  assert.equal((await list.source(0, 2, null)).next, MB2);
  await fire(byClass(e, "mail-search")[0], "input", { value: "sal" });
  const found = await byTag(e, "base-list-view")[0].source(0, 50, null);
  assert.deepEqual(found.items.map((i) => i.displayName), ["Sales"]);
  assert.ok(api.calls.some((c) => c.path.includes("&q=sal&prefix=true")));
});

test("mailboxes: a chosen one shows its protection, linking to its room and the seats of the room", async () => {
  const api = mailboxServer({ order: () => ({ body: {} }) });
  const e = await mount("mail-mailboxes", { api });
  await e.select(MB);
  await flush();
  assert.equal(byTag(e, "base-protected-by")[0].getAttribute("room"), PROT);
  const action = byTag(e, "base-action")[0];
  assert.equal(action.getAttribute("op"), "mail/linkMailboxRoom");
  assert.deepEqual(JSON.parse(action.getAttribute("params")), { id: MB });
  const seats = byTag(e, "base-room-seats")[0];
  assert.equal(seats.getAttribute("room"), ROOM);
  assert.equal(seats.getAttribute("object"), MB);
  assert.ok(seats.api);
  // a move that needs more calls: the action goes on with the cursor
  action.dispatchEvent({ type: "done", detail: { more: true, next: "c1" } });
  await flush();
  assert.deepEqual(JSON.parse(byTag(e, "base-action")[0].getAttribute("params")), { id: MB, next: "c1" });
});

test("mailboxes: without protectedBy, a mailbox the caller may not write names writing through an unprotected room", async () => {
  // lies in a work room as well: no protectedBy, but the kernel refuses writing under the protection
  const only = mailbox(MB, { name: "Office", server: "s", account: "a", depositWithPassword: true },
    { _may: { write: false, writeTypes: { "mail:Mailbox": false } } });
  let roomProtected = true;
  const serve = (o) => fakeApi((req) => {
    if (req.method === "GET" && req.path === `/v1/rooms/${ROOM}`) return { body: { id: ROOM, protected: roomProtected } };
    if (req.method === "GET" && req.path === `/v1/objects/${MB}`) return { body: o };
    if (req.method === "GET" && req.path === `/v1/objects/${MB}/ends/room?limit=1`) return { body: [{ id: ROOM }] };
    if (req.method === "GET" && req.path.startsWith("/v1/types/")) return { body: [] };
    return undefined;
  });
  let e = await mount("mail-mailboxes", { api: serve(only) });
  await e.select(MB);
  await flush();
  assert.equal(byTag(e, "base-protected-by").length, 0);
  assert.equal(byClass(e, "mail-write-note").length, 1);
  assert.match(textOf(byClass(e, "mail-write-note")[0]), /Writing only through an unprotected room of the mailbox/);
  // no room of the mailbox protected: a missing right is only that, no note
  roomProtected = false;
  e = await mount("mail-mailboxes", { api: serve(only) });
  await e.select(MB);
  await flush();
  assert.equal(byClass(e, "mail-write-note").length + byTag(e, "base-protected-by").length, 0);
  roomProtected = true;
  // write-protected: the line of the protecting room, no note
  e = await mount("mail-mailboxes", { api: serve({ ...only, protectedBy: PROT }) });
  await e.select(MB);
  await flush();
  assert.equal(byTag(e, "base-protected-by")[0].getAttribute("room"), PROT);
  assert.equal(byClass(e, "mail-write-note").length, 0);
  // may write: neither
  e = await mount("mail-mailboxes", { api: serve({ ...only, _may: { write: true } }) });
  await e.select(MB);
  await flush();
  assert.equal(byTag(e, "base-protected-by").length + byClass(e, "mail-write-note").length, 0);
  // the part of the mailbox counts before the whole; no _may (lists): unknown, no note
  assert.equal(rowOf({ ...only, _may: { write: false, writeTypes: { "mail:Mailbox": true } } }).mayWrite, true);
  assert.equal(rowOf(mailbox(MB, {})).mayWrite, null);
});

test("mailboxes: the switches are written with one update against the version read", async () => {
  const orders = [];
  const api = mailboxServer({ order: (req) => { orders.push(req); return { body: {} }; } });
  const e = await mount("mail-mailboxes", { api });
  await e.select(MB);
  await click(byClass(e, "mail-save")[0]);
  assert.equal(orders.length, 0);
  assert.match(textOf(e), /Nothing changed\./);
  await fire(byClass(e, "mail-switch-fetch")[0], "change", { checked: false });
  await fire(byClass(e, "mail-switch-depositWithPassword")[0], "change", { checked: false });
  // Save had the focus: drawn anew while saving and after it, the new Save has it again
  const save = byClass(e, "mail-save")[0];
  save.focus();
  await click(save);
  assert.notEqual(byClass(e, "mail-save")[0], save);
  assert.equal(document.activeElement, byClass(e, "mail-save")[0]);
  assert.deepEqual(orders[0].body, { ops: [{ op: "update", id: MB, types: { "mail:Mailbox": { depositWithPassword: false, fetch: false } } }], expectVersions: { [MB]: 3 } });
  assert.ok(orders[0].headers["Idempotency-Key"]);
  assert.match(textOf(e), /Saved\./);
});

test("mailboxes: a conflict keeps the switches; room.protected links the room", async () => {
  let answer = { status: 409, body: { error_id: "version.changed", description: "changed" } };
  const api = mailboxServer({ order: () => answer });
  const e = await mount("mail-mailboxes", { api });
  await e.select(MB);
  await fire(byClass(e, "mail-switch-fetch")[0], "change", { checked: false });
  await click(byClass(e, "mail-save")[0]);
  assert.match(textOf(e), /Someone else changed the mailbox/);
  assert.equal(e.draft.fetch, false);
  answer = { status: 409, body: { error_id: "room.protected", description: "protected", params: { room: PROT } } };
  await click(byClass(e, "mail-save")[0]);
  const lines = byTag(e, "base-protected-by").filter((x) => x.hasAttribute("refusal"));
  assert.equal(lines[0].getAttribute("room"), PROT);
});

test("mailboxes: after a conflict the draft is the state found with only my own changes over it; a failed read keeps its message", async () => {
  let attrs = { name: "Office", depositWithPassword: true, fetch: true };
  let readFails = false;
  const api = fakeApi((req) => {
    if (req.method === "GET" && req.path === `/v1/objects/${MB}`) {
      if (readFails) return { status: 403, body: { error_id: "rights.denied", description: "may not read" } };
      return { body: mailbox(MB, attrs) };
    }
    if (req.method === "GET" && req.path.startsWith(`/v1/objects/${MB}/ends/room`)) return { body: [] };
    if (req.method === "POST" && req.path === "/v1/orders") {
      // someone else switched depositWithPassword off meanwhile
      attrs = { ...attrs, depositWithPassword: false };
      return { status: 409, body: { error_id: "version.changed", description: "changed" } };
    }
    return undefined;
  });
  const e = await mount("mail-mailboxes", { api });
  await e.select(MB);
  await fire(byClass(e, "mail-switch-fetch")[0], "change", { checked: false });
  await click(byClass(e, "mail-save")[0]);
  assert.match(textOf(e), /Someone else changed the mailbox/);
  assert.equal(byClass(e, "mail-switch-depositWithPassword")[0].hasAttribute("checked"), false, "their switch");
  assert.equal(byClass(e, "mail-switch-fetch")[0].hasAttribute("checked"), false, "my switch");
  // saved again, the read after the next conflict fails: its message stays
  readFails = true;
  await click(byClass(e, "mail-save")[0]);
  assert.match(textOf(e), /may not read/);
  assert.doesNotMatch(textOf(e), /Someone else changed the mailbox/);
});

test("mailboxes: New mailbox is the form of createMailbox with all its parameters; done reads the list again", async () => {
  const api = mailboxServer();
  const e = await mount("mail-mailboxes", { api });
  // as in a browser: a form put into the page connects at once; it must have its api by then,
  // or it announces itself to the frame (`i3cm-operation-form`) although the page wires it
  const Form = customElements.get("mail-operation-form");
  const box = byClass(e, "mail-create")[0];
  const append = box.append, dispatch = Form.prototype.dispatchEvent, fired = [];
  box.append = function (...kids) { append.apply(this, kids); for (const k of kids) if (k instanceof Form) { k.isConnected = true; k.connectedCallback?.(); } };
  Form.prototype.dispatchEvent = function (ev) { fired.push([ev.type, typeof this.api]); return dispatch.call(this, ev); };
  try {
    await click(byClass(e, "mail-new")[0]);
  } finally {
    box.append = append;
    Form.prototype.dispatchEvent = dispatch;
  }
  assert.deepEqual(fired.filter(([type]) => type === "i3cm-operation-form"), []);
  const f = byTag(e, "mail-operation-form")[0];
  assert.equal(typeof f.api, "function");
  assert.equal(f.getAttribute("operation"), "mail:createMailbox");
  assert.deepEqual(CREATE_MAILBOX_SCHEMA.map((x) => x.name), ["name", "server", "account", "credentialRef", "description", "readers", "parent",
    "smtpServer", "smtpSecurity", "smtpAccount", "smtpCredentialRef", "sendFrom", "appendSent", "depositWithPassword", "fetch", "sendRate", "sendWindow"]);
  assert.equal(CREATE_MAILBOX_SCHEMA.find((x) => x.name === "readers").kind, "principals");
  const before = byTag(e, "base-list-view")[0].source;
  f.values = { name: "Office", server: "imap.example.org", account: "office@example.org" };
  await f.submit();
  await flush();
  const sent = api.calls.find((c) => c.path === "/v1/modules/mail/ops/createMailbox");
  assert.deepEqual(sent.body, { name: "Office", server: "imap.example.org", account: "office@example.org", appendSent: false, depositWithPassword: false, fetch: true });
  assert.notEqual(byTag(e, "base-list-view")[0].source, before, "the list reads again");
  assert.equal(e.selected.id, MB);
});

test("stock: the cursors of the next call, the totals and the first failure", () => {
  assert.deepEqual(nextParams("prepareStock", { next: "n1" }, { limit: 10 }), { limit: 10, after: "n1" });
  assert.equal(nextParams("prepareStock", { next: null }, {}), null);
  assert.deepEqual(nextParams("freezeStock", { next: "n2", dryRun: true }, { dryRun: true }), { after: "n2", dryRun: true });
  assert.deepEqual(nextParams("upgradeStock", { next: null, inbox: { next: "i" }, flags: { next: "f" } }, {}), { inboxAfter: "i", flagsAfter: "f" });
  assert.equal(nextParams("upgradeStock", { next: null, inbox: { next: null }, flags: { next: null } }, {}), null);
  // the direction of the stock goes on with its own cursor
  assert.deepEqual(nextParams("upgradeStock", { next: null, inbox: { next: null }, flags: { next: null }, direction: { next: "d" } }, { limit: 20 }), { limit: 20, directionAfter: "d" });
  assert.equal(nextParams("upgradeStock", { next: null, inbox: { next: null }, flags: { next: null }, direction: { next: null } }, {}), null);
  const tot = emptyTotals();
  addAnswer(tot, { done: 2, skipped: 1, firstFailure: null, inbox: { done: 1 } });
  addAnswer(tot, { done: 3, refused: 1, failed: 2, firstFailure: { mail: uid(1), error: "lock.held" }, busy: true });
  addAnswer(tot, { done: 1, firstFailure: { mail: uid(3), error: "later" } });
  assert.deepEqual(tot.firstFailure, { mail: uid(1), error: "lock.held" });
  assert.deepEqual(sumRows(tot), [["done", 6], ["inbox.done", 1], ["skipped", 1], ["refused", 1], ["failed", 2]]);
  // progress is read from the answer: work done, or the room of letterheads made
  assert.equal(madeProgress({ done: 0, skipped: 3, next: "a" }), false);
  assert.equal(madeProgress({ done: 0, inbox: { done: 2 } }), true);
  assert.equal(madeProgress({ frozen: 1 }), true);
  assert.equal(madeProgress({ phase: "letterheads", done: 0, next: "letterheads:", madeRoom: "letterheads" }), true);
});

test("stock: limit as the frame's form gives it (raw text) and as the stand-in gives it", () => {
  const [prepare, , freeze] = RUNS;
  assert.equal(limitOf("20"), 20);
  assert.equal(limitOf(" 7 "), 7);
  assert.equal(limitOf(""), undefined);
  assert.equal(limitOf(null), undefined);
  assert.equal(limitOf("1e3"), undefined);
  assert.equal(limitOf(30), 30);
  assert.deepEqual(firstParams(prepare, { limit: "" }, false), {});
  assert.deepEqual(firstParams(prepare, { limit: "20" }, false), { limit: 20 });
  assert.deepEqual(firstParams(freeze, { limit: 5 }, true), { limit: 5, dryRun: true });
  assert.deepEqual(firstParams(freeze, {}, false), { dryRun: false });
});

test("stock: the form starts a run, Continue goes on with the cursor until none is left", async () => {
  const sent = [];
  const answers = { prepareStock: [{ phase: "rooms", done: 2, next: "c1" }, { phase: "rooms", done: 1, protected: 1, next: "c2" }, { phase: "seats", done: 0, next: null }] };
  const api = fakeApi((req) => {
    const op = req.path.split("/").pop();
    sent.push([op, req.body]);
    return { body: answers[op]?.shift() ?? { done: 0, next: null } };
  });
  const e = await mount("mail-stock", { api });
  const sec = walk(e).find((x) => x.getAttribute?.("data-op") === "prepareStock");
  const form = byTag(sec, "mail-operation-form")[0];
  assert.ok(form.hasAttribute("keep"));
  form.values = { limit: 20 };
  await form.submit();
  await flush();
  assert.match(textOf(sec), /1 calls; not through yet/);
  await click(byClass(sec, "mail-continue")[0]);
  await click(byClass(sec, "mail-continue")[0]);
  assert.deepEqual(sent.map(([, b]) => b), [{ limit: 20 }, { limit: 20, after: "c1" }, { limit: 20, after: "c2" }]);
  assert.match(textOf(sec), /3 calls; the run is through/);
  assert.match(textOf(sec), /done3/);
  assert.match(textOf(sec), /protected1/);
  assert.ok(byClass(sec, "mail-continue")[0].hasAttribute("disabled"));
});

const stockPage = async (handler) => {
  const api = fakeApi(handler);
  const e = await mount("mail-stock", { api });
  e.pause = 0;
  return { api, e, sec: (op) => walk(e).find((x) => x.getAttribute?.("data-op") === op) };
};
const autoOn = (sec) => fire(byClass(sec, "mail-auto-box")[0], "change", { checked: true });

test("stock: automatic runs go on by themselves; freezeStock keeps its dry run and says so", async () => {
  const sent = [];
  let n = 0;
  const { sec } = await stockPage((req) => { sent.push(req.body); n++; return { body: { frozen: 1, next: n < 3 ? `c${n}` : null, dryRun: req.body.dryRun } }; });
  const s = sec("freezeStock");
  await autoOn(s);
  await byTag(s, "mail-operation-form")[0].dryRun();
  for (let i = 0; i < 5; i++) await flush();
  assert.deepEqual(sent, [{ dryRun: true }, { after: "c1", dryRun: true }, { after: "c2", dryRun: true }]);
  assert.match(textOf(s), /Dry run: nothing was written\. 3 calls; the run is through/);
  assert.match(textOf(byClass(s, "mail-sums")[0]), /Totals of the dry run/);
});

test("stock: a cursor named again without progress makes the automatic run wait; Continue goes on with it", async () => {
  const sent = [];
  const answers = [{ done: 1, next: "a" }, { done: 0, next: "b" }, { done: 0, next: "a" }, { done: 1, next: null }];
  const { sec } = await stockPage((req) => { sent.push(req.body); return { body: answers.shift() }; });
  const s = sec("prepareStock");
  await autoOn(s);
  await byTag(s, "mail-operation-form")[0].submit();
  for (let i = 0; i < 5; i++) await flush();
  // a, b, a again without work in between (A-B-A): it waits with next kept
  assert.deepEqual(sent, [{}, { after: "a" }, { after: "b" }]);
  assert.match(textOf(s), /named a cursor again without progress/);
  assert.ok(!byClass(s, "mail-continue")[0].hasAttribute("disabled"));
  await click(byClass(s, "mail-continue")[0]);
  for (let i = 0; i < 3; i++) await flush();
  assert.deepEqual(sent.slice(3), [{ after: "a" }]);
  assert.match(textOf(s), /4 calls; the run is through/);
});

test("stock: the room of letterheads made names the same cursor and goes on", async () => {
  const sent = [];
  const answers = [{ phase: "letterheads", done: 0, next: "letterheads:" }, { phase: "letterheads", done: 0, next: "letterheads:", madeRoom: "letterheads" },
    { phase: "letterheads", done: 1, next: null }];
  const { sec } = await stockPage((req) => { sent.push(req.body); return { body: answers.shift() }; });
  const s = sec("prepareStock");
  await autoOn(s);
  await byTag(s, "mail-operation-form")[0].submit();
  for (let i = 0; i < 5; i++) await flush();
  assert.deepEqual(sent, [{}, { after: "letterheads:" }, { after: "letterheads:" }]);
  assert.match(textOf(s), /3 calls; the run is through/);
});

test("stock: busy is not through: the same call waits for Continue", async () => {
  const sent = [];
  const answers = [{ done: 0, passed: 0, next: null, busy: true, inbox: { next: null }, flags: { next: null } }, { done: 2, passed: 1, protected: 1, next: null, inbox: { next: null }, flags: { next: null } }];
  const { sec } = await stockPage((req) => { sent.push(req.body); return { body: answers.shift() }; });
  const s = sec("upgradeStock");
  await autoOn(s);
  const f = byTag(s, "mail-operation-form")[0];
  f.values = { limit: "20" };
  await f.submit();
  for (let i = 0; i < 3; i++) await flush();
  assert.deepEqual(sent, [{ limit: 20 }]);
  assert.match(textOf(s), /The server is busy: continue later\./);
  assert.match(textOf(s), /not through yet/);
  await click(byClass(s, "mail-continue")[0]);
  for (let i = 0; i < 3; i++) await flush();
  assert.deepEqual(sent, [{ limit: 20 }, { limit: 20 }]);
  assert.match(textOf(s), /counted per call/);
});

test("stock: starting again during an automatic run stops the old one; Stop ends the new one; leaving stops", async () => {
  const sent = [];
  const gates = [];
  let n = 0;
  const { e, sec } = await stockPage(async (req) => {
    sent.push(req.body);
    if (req.body.after) await new Promise((r) => { gates.push(r); });
    n++;
    return { body: { done: 1, next: `c${n}` } };
  });
  const s = sec("prepareStock");
  await autoOn(s);
  const f = byTag(s, "mail-operation-form")[0];
  await f.submit();
  await flush();
  assert.deepEqual(sent, [{}, { after: "c1" }], "the first call and the first automatic one, which hangs");
  // start again while the automatic call hangs
  f.values = { limit: "5" };
  await f.submit();
  await flush();
  assert.deepEqual(sent.slice(2), [{ limit: 5 }, { limit: 5, after: "c2" }]);
  // the old call answers: its loop ends without a further call and without touching the new run
  gates[0]();
  await flush();
  assert.equal(sent.length, 4);
  // the page shows the new run only: one call so far, not the old run's answer
  assert.match(textOf(s), /Running… 1 calls so far\./);
  assert.equal(byTag(byClass(s, "mail-answers")[0], "li").length, 1);
  // Stop ends the new run after the call under way
  await click(byClass(s, "mail-stop")[0]);
  gates[1]();
  await flush();
  assert.equal(sent.length, 4);
  assert.ok(byClass(s, "mail-stop")[0].hasAttribute("hidden"));
  assert.match(textOf(s), /2 calls; not through yet/);
  // leaving the page stops a run after the call under way
  await click(byClass(s, "mail-continue")[0]);
  assert.equal(sent.length, 5);
  e.disconnectedCallback();
  gates[2]();
  await flush();
  assert.equal(sent.length, 5);
});

test("stock: the buttons and the status line stay across calls, so the focus stays; it follows the run", async () => {
  const gates = [];
  let n = 0;
  const { sec } = await stockPage(async (req) => {
    if (req.body.after) await new Promise((r) => { gates.push(r); });
    n++;
    return { body: { done: 1, next: n < 4 ? `c${n}` : null } };
  });
  const s = sec("prepareStock");
  await byTag(s, "mail-operation-form")[0].submit();
  await flush();
  const box = byClass(s, "mail-run-state")[0];
  const cont = byClass(box, "mail-continue")[0], stop = byClass(box, "mail-stop")[0], status = byClass(box, "mail-status")[0];
  const details = byClass(s, "mail-answers")[0];
  details.setAttribute("open", "");
  await autoOn(s);
  // Continue starts the automatic run: the focus goes to Stop, which stays the same element
  cont.focus();
  await click(cont);
  assert.equal(document.activeElement, stop);
  gates.shift()();
  await flush();
  assert.equal(byClass(s, "mail-stop")[0], stop);
  assert.equal(byClass(s, "mail-continue")[0], cont);
  assert.equal(byClass(box, "mail-status")[0], status);
  assert.equal(document.activeElement, stop, "an answer in between keeps the focus");
  assert.equal(byClass(s, "mail-answers")[0], details);
  assert.ok(details.hasAttribute("open"), "the opened answers stay open");
  assert.equal(byTag(details, "li").length, 2);
  // Stop: after the call under way the run waits, the focus goes to Continue
  await click(stop);
  gates.shift()();
  await flush();
  assert.ok(stop.hasAttribute("hidden"));
  assert.equal(document.activeElement, cont);
  assert.match(textOf(status), /3 calls; not through yet/);
  // the last call: nothing to continue, the focus on the status line
  stop.focus();
  await click(cont);
  gates.shift()();
  await flush();
  assert.match(textOf(status), /4 calls; the run is through/);
  assert.equal(document.activeElement, status);
});

test("stock: inside a shadow root the focus is read at the root, not at the document", async () => {
  let release;
  const { e, sec } = await stockPage(async (req) => {
    if (req.body.after) await new Promise((r) => { release = r; });
    return { body: { done: 1, next: req.body.after ? null : "c1" } };
  });
  const s = sec("prepareStock");
  await byTag(s, "mail-operation-form")[0].submit();
  await flush();
  const box = byClass(s, "mail-run-state")[0];
  const cont = byClass(box, "mail-continue")[0], stop = byClass(box, "mail-stop")[0];
  // the document names the host; the shadow root names Continue
  const root = { activeElement: cont };
  e.getRootNode = () => root;
  document.activeElement = e;
  await click(cont);
  assert.equal(document.activeElement, stop);
  release();
  await flush();
});

test("stock: a refusal while going on stops and is shown", async () => {
  let first = true;
  const api = fakeApi(() => {
    if (first) { first = false; return { body: { done: 1, next: "c1" } }; }
    return { status: 403, body: { error_id: "mail.not_mailbox_admin", description: "not a mailbox administrator" } };
  });
  const e = await mount("mail-stock", { api });
  const sec = walk(e).find((x) => x.getAttribute?.("data-op") === "upgradeStock");
  await byTag(sec, "mail-operation-form")[0].submit();
  await flush();
  await click(byClass(sec, "mail-continue")[0]);
  assert.match(textOf(sec), /not a mailbox administrator/);
});

const SEAT = (room, extra = {}) => ({ room, seat: "owner", kind: "mail:mailbox", holder: uid(40), ...extra });

test("my mailbox: none yet offers createOwnMailbox; afterwards it is shown", async () => {
  let made = false;
  const api = fakeApi((req) => {
    if (req.path === "/v1/me/seats") return { body: { seats: made ? [SEAT(ROOM, { serves: [{ id: MB, title: "me" }] })] : [SEAT(uid(41), { via: { id: uid(42) } })] } };
    if (req.path === "/v1/objects/batch") return batch({ [MB]: mailbox(MB, { name: "Mine", account: "me@example.org", server: "client", access: "client" }) })(req);
    if (req.path === "/v1/modules/mail/ops/createOwnMailbox") { made = true; return { body: { mailbox: MB, room: ROOM, created: true, seated: ["owner"] } }; }
    return undefined;
  });
  const e = await mount("mail-my-mailbox", { api });
  assert.match(textOf(e), /no mailbox of your own yet/);
  const f = byTag(e, "mail-operation-form")[0];
  assert.equal(f.getAttribute("operation"), "mail:createOwnMailbox");
  f.values = { account: "me@example.org" };
  await f.submit();
  await flush();
  assert.deepEqual(api.calls.find((c) => c.path.endsWith("createOwnMailbox")).body, { account: "me@example.org" });
  assert.match(textOf(e), /You have a mailbox of your own/);
  assert.match(textOf(e), /Mine/);
  assert.match(textOf(e), /me@example\.org/);
});

test("my mailbox: without serves, the mailbox with server client in the seat's room", async () => {
  const api = fakeApi((req) => {
    if (req.path === "/v1/me/seats") return { body: { seats: [SEAT(ROOM)] } };
    if (req.path.startsWith("/v1/types/mail%3AMailbox/objects?where=")) return { body: [{ id: MB }, { id: MB2 }] };
    if (req.path === "/v1/objects/batch") return batch({
      [MB]: mailbox(MB, { name: "Mine", account: "me@example.org", server: "client" }, { room: ROOM }),
      [MB2]: mailbox(MB2, { name: "Other", account: "x@example.org", server: "client" }, { room: uid(50) }),
    })(req);
    return undefined;
  });
  const e = await mount("mail-my-mailbox", { api });
  assert.match(textOf(e), /Mine/);
  assert.doesNotMatch(textOf(e), /Other/);
});

test("my mailbox: without serves, the list is read page by page until the own mailbox is found", async () => {
  const { OWN_PAGE } = await import("../../i3cm/ui/my-mailbox.ts");
  const first = Array.from({ length: OWN_PAGE }, (_, i) => ({ id: uid(1000 + i) }));
  const paths = [];
  const api = fakeApi((req) => {
    if (req.path === "/v1/me/seats") return { body: { seats: [SEAT(ROOM)] } };
    if (req.path.startsWith("/v1/types/mail%3AMailbox/objects?where=")) {
      paths.push(req.path);
      return { body: req.path.includes("&after=") ? [{ id: MB }] : first };
    }
    if (req.path === "/v1/objects/batch") return { body: { objects: req.body.ids.map((i) => (i === MB
      ? mailbox(MB, { name: "Mine", account: "me@example.org", server: "client" }, { room: ROOM })
      : mailbox(i, { name: "Other", account: "x@example.org", server: "client" }, { room: uid(50) }))), missing: [] } };
    return undefined;
  });
  const e = await mount("mail-my-mailbox", { api });
  assert.match(textOf(e), /Mine/);
  assert.equal(paths.length, 2);
  assert.ok(paths[1].endsWith(`&limit=${OWN_PAGE}&after=${encodeURIComponent(first.at(-1).id)}`), paths[1]);
});

test("the pages bring their style themselves, one in the code for all", async () => {
  const { PAGE_CSS } = await import("../../i3cm/ui/common.ts");
  const e = await mount("mail-stock", { api: fakeApi(() => undefined) });
  const style = e.children[0];
  assert.equal(style.localName, "style");
  assert.equal(textOf(style), PAGE_CSS);
  assert.match(PAGE_CSS, /mail-mailboxes, mail-stock, mail-my-mailbox, mail-letterheads \{ display: block;/);
});

test("stock and switches: sent again after a network failure, the same key; after an answer a new one", async () => {
  let fail = true;
  const keys = [];
  const { sec } = await stockPage((req) => {
    keys.push([req.body.after ?? null, req.headers["Idempotency-Key"]]);
    if (req.body.after && fail) { fail = false; throw new TypeError("network down"); }
    return { body: { done: 1, next: req.body.after ? null : "c1" } };
  });
  const s = sec("prepareStock");
  await byTag(s, "mail-operation-form")[0].submit();
  await flush();
  await click(byClass(s, "mail-continue")[0]);
  assert.match(textOf(s), /network down/);
  await click(byClass(s, "mail-continue")[0]);
  assert.match(textOf(s), /the run is through/);
  // the failed call and its repeat with one key; the form's first call had its own
  assert.equal(keys.length, 3);
  assert.equal(keys[1][0], "c1");
  assert.equal(keys[1][1], keys[2][1]);
  assert.notEqual(keys[0][1], keys[1][1]);
  // the switches: a refusal spends the key, a network failure keeps it
  const orders = [];
  let answer = () => { throw new TypeError("network down"); };
  const api = mailboxServer({ order: (req) => { orders.push(req.headers["Idempotency-Key"]); return answer(); } });
  const e = await mount("mail-mailboxes", { api });
  await e.select(MB);
  await fire(byClass(e, "mail-switch-fetch")[0], "change", { checked: false });
  await click(byClass(e, "mail-save")[0]);
  await click(byClass(e, "mail-save")[0]);
  answer = () => ({ status: 403, body: { error_id: "room.protected", description: "protected", params: { room: PROT } } });
  await click(byClass(e, "mail-save")[0]);
  await click(byClass(e, "mail-save")[0]);
  assert.equal(orders.length, 4);
  assert.equal(orders[0], orders[1]);
  assert.equal(orders[1], orders[2]);
  assert.notEqual(orders[2], orders[3]);
  // only the last request without an answer keeps its key: A (no answer), B, A again is new
  const { RetryKeys } = await import("../../i3cm/ui/common.ts");
  const seen = [];
  let down = true;
  const k = new RetryKeys();
  const kApi = fakeApi((req) => { seen.push(req.headers["Idempotency-Key"]); if (down) throw new TypeError("down"); return { body: {} }; });
  await k.post(kApi, "/v1/orders", { a: 1 }).catch(() => {});
  down = false;
  await k.post(kApi, "/v1/orders", { b: 1 });
  await k.post(kApi, "/v1/orders", { a: 1 });
  assert.equal(new Set(seen).size, 3);
  // idempotency.in_progress keeps the key for the same call; idempotency.conflict spends it
  const seen2 = [];
  let reply = { status: 409, body: { error_id: "idempotency.in_progress", description: "running" } };
  const k2 = new RetryKeys();
  const k2Api = fakeApi((req) => { seen2.push(req.headers["Idempotency-Key"]); return reply; });
  await k2.post(k2Api, "/v1/orders", { a: 1 }).catch(() => {});
  reply = { status: 409, body: { error_id: "idempotency.conflict", description: "other" } };
  await k2.post(k2Api, "/v1/orders", { a: 1 }).catch(() => {});
  await k2.post(k2Api, "/v1/orders", { a: 1 }).catch(() => {});
  assert.equal(seen2[0], seen2[1]);
  assert.notEqual(seen2[1], seen2[2]);
  // a gateway's 502/503/504 without an error id keeps the key; a 503 with one spends it; other values get a new one
  const seen3 = [];
  let r3 = { status: 502, body: {} };
  const k3 = new RetryKeys();
  const k3Api = fakeApi((req) => { seen3.push(req.headers["Idempotency-Key"]); return r3; });
  for (const status of [502, 503, 504]) { r3 = { status, body: {} }; await k3.post(k3Api, "/v1/orders", { a: 1 }).catch(() => {}); }
  r3 = { status: 503, body: { error_id: "tenant.syncing", description: "syncing" } };
  await k3.post(k3Api, "/v1/orders", { a: 1 }).catch(() => {});
  r3 = { status: 503, body: {} };
  await k3.post(k3Api, "/v1/orders", { a: 1 }).catch(() => {});
  await k3.post(k3Api, "/v1/orders", { a: 2 }).catch(() => {});
  assert.equal(new Set(seen3.slice(0, 4)).size, 1);
  assert.notEqual(seen3[4], seen3[3]);
  assert.notEqual(seen3[5], seen3[4]);
});

test("letterheads: the old ones with whether they were brought over, and the way to tpl", async () => {
  const L1 = uid(60), L2 = uid(61), S = uid(62);
  const api = fakeApi((req) => {
    if (req.path.startsWith("/v1/types/mail%3ALetterhead/objects")) return { body: [{ id: L1 }, { id: L2 }] };
    if (req.path === "/v1/objects/batch") return batch({
      [L1]: { id: L1, parts: [{ type: "mail:Letterhead", attributes: { name: "Old", convertedTo: S } }] },
      [L2]: { id: L2, parts: [{ type: "mail:Letterhead", attributes: { name: "Older" } }] },
    })(req);
    return undefined;
  });
  const e = await mount("mail-letterheads", { api });
  const text = textOf(e);
  assert.match(text, /2 letterheads that you read, 1 not brought over yet/);
  assert.match(text, /yes, open the series/);
  assert.equal(byClass(e, "mail-link-tpl")[0].getAttribute("href"), "#p=tpl/main");
  assert.ok(walk(e).some((x) => x.getAttribute?.("href") === `#a=_id&n=o:${S}`));
  assert.equal(api.calls.filter((c) => c.method !== "GET" && c.path !== "/v1/objects/batch").length, 0, "it writes nothing");
});
