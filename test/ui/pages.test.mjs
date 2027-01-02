// The pages of the module: mailboxes, stock, my mailbox and letterheads, against a fake server.
import { test } from "node:test";
import assert from "node:assert/strict";
import { byClass, byTag, click, fakeApi, fire, flush, mount, textOf, uid, walk } from "./helpers.mjs";
// after helpers.mjs installed the DOM: the components extend the frame's element class
const { addAnswer, emptyTotals, nextParams, sumRows } = await import("../../i3cm/ui/stock.ts");
const { CREATE_MAILBOX_SCHEMA } = await import("../../i3cm/ui/mailboxes.ts");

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
  await click(byClass(e, "mail-save")[0]);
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

test("mailboxes: New mailbox is the form of createMailbox with all its parameters; done reads the list again", async () => {
  const api = mailboxServer();
  const e = await mount("mail-mailboxes", { api });
  await click(byClass(e, "mail-new")[0]);
  const f = byTag(e, "mail-operation-form")[0];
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
  const tot = emptyTotals();
  addAnswer(tot, { done: 2, skipped: 1, firstFailure: null, inbox: { done: 1 }, protectedRooms: 1 });
  addAnswer(tot, { done: 3, refused: 1, failed: 2, firstFailure: { mail: uid(1), error: "lock.held" }, protectedRooms: [uid(2)] });
  addAnswer(tot, { done: 1, firstFailure: { mail: uid(3), error: "later" } });
  assert.deepEqual(tot.firstFailure, { mail: uid(1), error: "lock.held" });
  assert.deepEqual(tot.protectedRooms, [uid(2)]);
  assert.deepEqual(sumRows(tot), [["done", 6], ["inbox.done", 1], ["skipped", 1], ["refused", 1], ["failed", 2], ["protectedRooms", 1]]);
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

test("stock: automatic runs go on by themselves; the same cursor twice stops; freezeStock keeps its dry run", async () => {
  const sent = [];
  let n = 0;
  const api = fakeApi((req) => { sent.push(req.body); n++; return { body: { frozen: 1, next: n < 3 ? `c${n}` : "c2", dryRun: req.body.dryRun } }; });
  const e = await mount("mail-stock", { api });
  const sec = walk(e).find((x) => x.getAttribute?.("data-op") === "freezeStock");
  await fire(byClass(sec, "mail-auto-box")[0], "change", { checked: true });
  const form = byTag(sec, "mail-operation-form")[0];
  await form.dryRun();
  for (let i = 0; i < 5; i++) await flush();
  assert.deepEqual(sent, [{ dryRun: true }, { after: "c1", dryRun: true }, { after: "c2", dryRun: true }]);
  assert.match(textOf(sec), /same cursor again/);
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
  assert.match(text, /2 letterheads, 1 not brought over yet/);
  assert.match(text, /yes, open the series/);
  assert.equal(byClass(e, "mail-link-tpl")[0].getAttribute("href"), "#p=tpl/main");
  assert.ok(walk(e).some((x) => x.getAttribute?.("href") === `#a=_id&n=o:${S}`));
  assert.equal(api.calls.filter((c) => c.method !== "GET" && c.path !== "/v1/objects/batch").length, 0, "it writes nothing");
});
