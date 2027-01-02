// The work page Mail (<mail-work>) and its form (<mail-compose>), against a fake server: the
// mailboxes with their counts, the list newest first with search and "Load more", reading a mail
// (also with a hostile subject and text), reply, reply to all, forward, edit, send and withdraw.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ApiError, byClass, byTag, click, fakeApi, fire, flush, mount, t, textOf, uid, walk } from "./helpers.mjs";
const { composeCall, composeValues, splitAddresses, NO_SUBJECT } = await import("../../i3cm/ui/compose.ts");
const { CAP, END_PAGE, MD_OPTIONS, CALLS_PARALLEL, gated, COUNT_PARALLEL, BATCH_PARALLEL, COUNT_LIMIT, countText, addressOf, mailWindow, mailRowOf, replyAllCc, stateOf, stateText, directionText, byDirection, originText } = await import("../../i3cm/ui/work.ts");

const MB = uid(21), MB2 = uid(22), PROT = uid(23), ATT = uid(24), SRC = uid(25);
const M = (n) => uid(100 + n);
const mailbox = (id, attrs) => ({ id, _version: 1, parts: [{ type: "mail:Mailbox", attributes: attrs }] });
/** A mail with its parts; `refs` are the references the batch gives. */
const mail = (id, attrs, { parts = [], refs = {}, ...extra } = {}) => ({
  id, _version: 4, frozen: false, texts: [],
  parts: [{ type: "mail:Mail", attributes: attrs }, { type: "dms:Document", attributes: { title: attrs.subject ?? "(no subject)" } }, ...parts],
  references: { mailbox: [MB], ...refs }, ...extra,
});
const EVIL = "<img src=x onerror=alert(1)><script>alert(2)</script>";

/**
 * A fake kernel. The end `mails` of a mailbox lists its mails in link order (the order of `mails`,
 * or `order`, which a test may extend), paged by position; `hidden` are links the caller cannot
 * read: they take positions but are left out after paging. `mails.count()` counts the readable
 * ones up to 1000, as the kernel evaluates at most that many, or gives `count` where a test sets it.
 */
function server({ mails, texts = {}, on = () => undefined, reverseBatch = false, hidden = new Set(), count = null, order: linkOrder = null } = {}) {
  const boxes = { [MB]: mailbox(MB, { name: "Office", account: "office@example.org", sendFrom: "office@example.org" }), [MB2]: mailbox(MB2, { name: "Archive", account: "archive@example.org" }) };
  const all = mails ?? {
    [M(1)]: mail(M(1), { subject: "Offer", from: "anna@example.org", sender: "Anna", to: ["office@example.org"], cc: ["bob@example.org"], receivedAt: "2027-01-02T10:00:00Z", direction: "in", directionBy: "heuristic" },
      { parts: [{ type: "mail:Imported", attributes: { importedAt: "2027-01-02T10:00:00Z" } }], refs: { attachments: [ATT] }, texts: ["dms:md", "dms:txt"], protectedBy: PROT }),
    [M(2)]: mail(M(2), { subject: "Draft to Bob", to: ["bob@example.org"], from: "office@example.org", sendStatus: "draft", receivedAt: "2027-01-01T09:00:00Z", direction: "out", directionBy: "module" }, { texts: ["dms:md"] }),
    [M(3)]: mail(M(3), { subject: "Nested", from: "x@example.org", receivedAt: "2027-01-01T08:00:00Z" }, { refs: { carrier: [M(1)] } }),
    [M(4)]: mail(M(4), { subject: "Other box", from: "y@example.org", receivedAt: "2027-01-01T07:00:00Z" }, { refs: { mailbox: [MB2] } }),
    [M(5)]: mail(M(5), { subject: "Queued", to: ["carl@example.org"], from: "office@example.org", sendStatus: "draft", receivedAt: "2026-12-31T07:00:00Z" },
      { parts: [{ type: "mail:SendOrder", attributes: { since: "2026-12-31T07:00:00Z" } }] }),
  };
  const order = linkOrder ?? Object.keys(all);
  const linked = (box) => order.filter((id) => (all[id]?.references.mailbox ?? []).includes(box));
  const api = fakeApi(async (req) => {
    const hit = await on(req);
    if (hit) return hit;
    const p = req.path;
    if (req.method === "GET" && p.startsWith("/v1/types/mail%3AMailbox/objects?limit=")) return { body: [{ id: MB }, { id: MB2 }] };
    const end = /^\/v1\/objects\/([^/]+)\/ends\/mails\?limit=(\d+)&offset=(\d+)(?:&q=([^&]*)&prefix=true)?$/.exec(p);
    if (req.method === "GET" && end) {
      const [, box, limit, offset, q] = end;
      assert.ok(Number(limit) >= 1 && Number(limit) <= 1000, `limit ${limit}`);
      const ids = linked(box)
        .filter((id) => !q || JSON.stringify(all[id]).toLowerCase().includes(decodeURIComponent(q).toLowerCase()));
      const from = Number(offset), to = from + Number(limit);
      return { body: ids.slice(from, to).filter((id) => !hidden.has(id)).map((id) => ({ id })), headers: to < ids.length ? { "I3cm-Next": String(to) } : {} };
    }
    if (req.method === "POST" && p === "/v1/objects/batch") {
      const pool = { ...boxes, ...all, [ATT]: { id: ATT, parts: [{ type: "dms:Document", attributes: { title: EVIL } }] }, [SRC]: { id: SRC, parts: [{ type: "mail:Source", attributes: { origin: "imap", account: "office@example.org", path: "INBOX", at: "2027-01-02T10:01:00Z" } }] } };
      const objects = req.body.ids.map((i) => pool[i]).filter(Boolean);
      return { body: { objects: reverseBatch ? objects.reverse() : objects, missing: [] } };
    }
    const ev = /^\/v1\/objects\/([^/]+)\/eval\?expr=mails\.count\(\)$/.exec(p);
    if (ev) return { body: [count ?? Math.min(1000, linked(ev[1]).filter((id) => !hidden.has(id)).length)] };
    const obj = /^\/v1\/objects\/([^/?]+)$/.exec(p);
    if (req.method === "GET" && obj && all[obj[1]]) { const { references, ...o } = all[obj[1]]; return { body: o }; }
    const tx = /^\/v1\/objects\/([^/]+)\/texts\/dms%3A(md|txt)$/.exec(p);
    if (tx) return texts[`${tx[1]}:${tx[2]}`] != null ? { body: texts[`${tx[1]}:${tx[2]}`] } : undefined;
    if (p === `/v1/objects/${M(1)}/ends/attachments?limit=100`) return { body: [{ id: ATT, displayName: EVIL }] };
    if (p === `/v1/objects/${M(1)}/ends/sources?limit=50`) return { body: [{ id: SRC }] };
    if (/\/ends\/(attachments|sources)\?limit=/.test(p)) return { body: [] };
    return undefined;
  });
  return api;
}

const ops = (api, op) => api.calls.filter((c) => c.path === `/v1/modules/mail/ops/${op}`);

test("states from the parts of a mail", () => {
  const o = (parts, attrs = {}, extra = {}) => ({ id: M(9), parts: [{ type: "mail:Mail", attributes: attrs }, ...parts], ...extra });
  assert.equal(stateOf(o([], { sendStatus: "draft" })), "draft");
  assert.equal(stateOf(o([{ type: "mail:SendOrder", attributes: {} }], { sendStatus: "draft" })), "sending");
  assert.equal(stateOf(o([{ type: "mail:SendOrder", attributes: { unclearAt: "2027-01-02T10:00:00Z" } }])), "unclear");
  assert.equal(stateOf(o([{ type: "mail:SendLog", attributes: { outcome: "sent" } }])), "sent");
  assert.equal(stateOf(o([], { sendStatus: "sent" })), "sent");
  assert.equal(stateOf(o([{ type: "mail:SendLog", attributes: { outcome: "failed" } }], { sendStatus: "draft" })), "failed");
  assert.equal(stateOf(o([{ type: "mail:SendLog", attributes: { outcome: "withdrawn" } }], { sendStatus: "draft" })), "draft");
  assert.equal(stateOf(o([{ type: "mail:Imported", attributes: {} }])), "received");
  const frozen = mailRowOf(o([{ type: "mail:Imported", attributes: {} }], {}, { frozen: true }));
  assert.equal(stateText(t, frozen), "received · frozen");
});

test("the page lists the mailboxes with their counts; no mailbox leads to My mailbox", async () => {
  const api = server();
  const e = await mount("mail-work", { api });
  await flush();
  const boxes = byClass(e, "mail-work-box");
  // by name, with the count the kernel evaluates
  assert.deepEqual(boxes.map((b) => textOf(b)), ["Archive (1)", "Office (4)"]);
  assert.equal(boxes[0].getAttribute("aria-current"), "true");
  const none = await mount("mail-work", { api: fakeApi((req) => (req.path.startsWith("/v1/types/") ? { body: [] } : undefined)) });
  assert.match(textOf(none), /You read no mailbox yet\./);
  assert.equal(byClass(none, "mail-work-own-link")[0].getAttribute("href"), "#p=mail/my-mailbox");
  assert.equal(byClass(none, "mail-work-table").length, 0);
});

test("the list of a mailbox: newest first, no nested mail, no mail of another mailbox, the columns", async () => {
  const api = server();
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await flush();
  const rows = byClass(e, "mail-work-row");
  assert.deepEqual(rows.map((r) => r.getAttribute("data-id")), [M(1), M(2), M(5)]);
  const cells = (r) => byTag(r, "td").map((c) => textOf(c));
  assert.equal(cells(rows[0])[1], "Anna <anna@example.org>");
  assert.deepEqual(cells(rows[0]).slice(2), ["Offer", "1", "received", "received"]);
  assert.deepEqual(cells(rows[1]).slice(1), ["→ bob@example.org", "Draft to Bob", "", "draft", "sent"]);
  assert.equal(cells(rows[2])[4], "being sent");
  // a mail stored before the direction was known
  assert.equal(cells(rows[2])[5], "direction unknown");
  // the mailbox's end, and the batch with references
  assert.ok(api.calls.some((c) => c.path === `/v1/objects/${MB}/ends/mails?limit=${END_PAGE}&offset=0`));
  assert.ok(!api.calls.some((c) => c.path.startsWith("/v1/types/mail%3AMail/")));
  assert.ok(api.calls.some((c) => c.path === "/v1/objects/batch" && c.body.references === true));
  assert.equal(byClass(e, "mail-work-more").length, 0);
});

test("search asks q with prefix; an empty result says so", async () => {
  const api = server();
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await fire(byClass(e, "mail-work-search")[0], "input", { value: "Draft to" });
  await click(byClass(e, "mail-work-search-go")[0]);
  assert.ok(api.calls.some((c) => c.path.includes("&q=Draft%20to&prefix=true")));
  assert.deepEqual(byClass(e, "mail-work-row").map((r) => r.getAttribute("data-id")), [M(2)]);
  await e.search("nothing-like-it");
  await flush();
  assert.match(textOf(e), /No mail of this mailbox matches the search\./);
});

test("a small mailbox behind many mails of another one is complete, newest first, whatever order the batch answers in", async () => {
  const mails = {};
  for (let i = 0; i < 600; i++) mails[uid(1000 + i)] = mail(uid(1000 + i), { subject: `other ${i}`, receivedAt: "2027-01-02T00:00:00Z" }, { refs: { mailbox: [MB2] } });
  // linked oldest first, with the attachments telling them apart
  for (let i = 0; i < 12; i++) mails[uid(2000 + i)] = mail(uid(2000 + i), { subject: `mine ${i}`, receivedAt: `2026-12-${String(10 + i).padStart(2, "0")}T00:00:00Z` }, { refs: { attachments: Array(i).fill(ATT) } });
  const api = server({ mails, reverseBatch: true });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await flush();
  const rows = byClass(e, "mail-work-row");
  assert.equal(rows.length, 12);
  assert.deepEqual(rows.map((r) => r.getAttribute("data-id")), Array.from({ length: 12 }, (_, i) => uid(2011 - i)));
  // each row has its own mail's values, not those of a neighbour in the batch
  assert.deepEqual(rows.map((r) => textOf(byTag(r, "td")[3])), Array.from({ length: 12 }, (_, i) => (11 - i ? String(11 - i) : "")));
  assert.equal(e.cursor, null);
  assert.equal(byClass(e, "mail-work-partial").length + byClass(e, "mail-work-more").length, 0);
});

const ends = (api, box = MB) => api.calls.filter((c) => c.path.startsWith(`/v1/objects/${box}/ends/mails?`));
const at = (i) => new Date(Date.UTC(2026, 0, 1) + i * 60000).toISOString();

test("a mailbox above the cap shows its newest mails at once; a count of 1000 is 1000+, the ids are listed from the start; Load more brings the older ones", async () => {
  // 2,500 mails linked oldest first, as the kernel's end lists them
  const mails = {};
  for (let i = 0; i < 2500; i++) mails[uid(10000 + i)] = mail(uid(10000 + i), { subject: `m ${i}`, receivedAt: at(i) });
  const order = Object.keys(mails);
  const api = server({ mails, order, on: (req) => {
    if (req.path !== "/v1/modules/mail/ops/draft") return undefined;
    // a new draft is linked last
    const id = uid(19999);
    mails[id] = mail(id, { subject: req.body.subject, sendStatus: "draft", to: req.body.to, receivedAt: at(9999) });
    order.push(id);
    return { body: { mail: id } };
  } });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await flush();
  const ids = () => byClass(e, "mail-work-row").map((r) => r.getAttribute("data-id"));
  assert.equal(ids().length, CAP);
  // the newest first, the oldest 500 not yet
  assert.equal(ids()[0], uid(10000 + 2499));
  assert.equal(ids().at(-1), uid(10000 + 500));
  // the kernel counts 1000 of 2,500: at least 1000, so the ids are listed from the start to the
  // end (ids only) and only the last 2,000 are read in batches
  assert.equal(COUNT_LIMIT, 1000);
  assert.deepEqual(ends(api).map((c) => c.path), [0, 1000, 2000].map((o) => `/v1/objects/${MB}/ends/mails?limit=${END_PAGE}&offset=${o}`));
  assert.equal(textOf(byClass(e, "mail-work-box").find((b) => b.getAttribute("data-id") === MB)), "Office (1000+)");
  assert.equal(api.calls.filter((c) => c.path === "/v1/objects/batch" && c.body.references === true).reduce((n, c) => n + c.body.ids.length, 0), CAP);
  assert.equal(textOf(byClass(e, "mail-work-partial")[0]), `Showing the ${CAP} most recent mails of this mailbox; use the search, or load more.`);
  assert.doesNotMatch(textOf(e), /holds no mail|of 1000/);
  // the older 500 were listed already: Load more only reads them
  const listed = ends(api).length;
  await click(byClass(e, "mail-work-more")[0]);
  assert.equal(ends(api).length, listed);
  assert.equal(ids().length, 2500);
  assert.equal(ids()[0], uid(10000 + 2499));
  assert.equal(ids().at(-1), uid(10000));
  assert.equal(byClass(e, "mail-work-partial").length + byClass(e, "mail-work-more").length, 0);
  // a new draft: the list read again begins with it
  e.newMail();
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-to")[0], "input", { value: "dora@example.org" });
  await fire(byClass(form, "mail-compose-input-subject")[0], "input", { value: "Fresh draft" });
  await click(byClass(form, "mail-compose-submit")[0]);
  await flush();
  assert.equal(ids()[0], uid(19999));
  assert.equal(ids().length, CAP);
  assert.equal(textOf(byClass(e, "mail-work-partial")[0]), `Showing the ${CAP} most recent mails of this mailbox; use the search, or load more.`);
  assert.match(textOf(byClass(e, "mail-work-read")[0]), /Fresh draft/);
});

test("unreadable links take positions: an empty page is not the end, a count too high reads further back, and it ends", async () => {
  const mails = {};
  for (let i = 0; i < 3000; i++) mails[uid(30000 + i)] = mail(uid(30000 + i), { subject: `u ${i}`, receivedAt: at(i) });
  const keys = Object.keys(mails);
  // the links 1000 to 1999 are of mails the caller cannot read: a whole page comes back empty
  const hidden = new Set(keys.slice(1000, 2000));
  const api = server({ mails, hidden });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await flush();
  const rows = byClass(e, "mail-work-row");
  assert.equal(rows.length, 2000);
  assert.equal(rows[0].getAttribute("data-id"), keys[2999]);
  assert.equal(rows.at(-1).getAttribute("data-id"), keys[0]);
  assert.ok(ends(api).some((c) => c.path.endsWith("offset=1000")), "the empty page was passed, not taken for the end");
  assert.equal(e.cursor, null);
  assert.doesNotMatch(textOf(e), /holds no mail/);
  // a count at or above the limit is no exact number: listed from the start, never an offset from it
  const high = server({ mails: Object.fromEntries(keys.slice(0, 2500).map((k) => [k, mails[k]])), count: 5000 });
  const w = await mailWindow(high, MB, "", null);
  assert.equal(w.rows.length, CAP);
  const got = new Set(w.rows.map((r) => r.id));
  assert.ok(got.has(keys[2499]) && got.has(keys[500]) && !got.has(keys[499]), "the newest 2,000");
  assert.deepEqual(w.cursor.older, keys.slice(0, 500));
  assert.deepEqual(ends(high).map((c) => c.path.replace(/.*offset=/, "")), ["0", "1000", "2000"]);
  assert.equal(w.total, null);
  // below the limit the count is exact and shown as it is
  assert.deepEqual([countText(999), countText(1000), countText(1200)], ["999", "1000+", "1000+"]);
  const exact = await mailWindow(server({ count: 999 }), MB, "", null);
  assert.equal(exact.total, 999);
  const rest = await mailWindow(high, MB, "", w.cursor);
  assert.equal(rest.rows.length, 500);
  assert.deepEqual(rest.cursor, { older: [], start: 0 });
  // a mailbox whose end has no mail at all: one request, then the end
  const none = fakeApi((req) => (req.path.includes("/eval?") ? { body: [0] } : req.path.includes("/ends/mails") ? { body: [] } : undefined));
  const z = await mailWindow(none, MB, "", null);
  assert.deepEqual([z.rows.length, z.cursor.start, z.cursor.older.length], [0, 0, 0]);
  assert.equal(ends(none).length, 1);
});

test("the batches of a large list run a few at a time, and the rows keep their mails whatever order the answers come in", async () => {
  const mails = {};
  for (let i = 0; i < 600; i++) mails[uid(60000 + i)] = mail(uid(60000 + i), { subject: `p ${i}`, receivedAt: at(i) }, { refs: { attachments: Array(i % 7).fill(ATT) } });
  let running = 0, most = 0, n = 0;
  const api = server({ mails, on: async (req) => {
    if (req.path !== "/v1/objects/batch" || req.body.references !== true) return undefined;
    running++; most = Math.max(most, running);
    // the batches answer in a shuffled order
    await new Promise((r) => setTimeout(r, 1 + ((n++ * 7) % 5)));
    running--;
    return undefined;
  } });
  const w = await mailWindow(api, MB, "", null);
  assert.ok(most <= BATCH_PARALLEL && most > 1, `at most ${BATCH_PARALLEL} at once (${most})`);
  assert.equal(w.rows.length, 600);
  for (const r of w.rows) assert.equal(r.attachments, Number(r.subject.slice(2)) % 7, r.subject);
});

test("a search lists its hits from the start and shows the newest; more than the cap says so without a total", async () => {
  const mails = {};
  for (let i = 0; i < 2200; i++) mails[uid(40000 + i)] = mail(uid(40000 + i), { subject: i % 2 ? `odd ${i}` : `even ${i}`, receivedAt: at(i) });
  for (let i = 0; i < 3000; i++) mails[uid(50000 + i)] = mail(uid(50000 + i), { subject: `odd other ${i}`, receivedAt: at(i) }, { refs: { mailbox: [MB2] } });
  const api = server({ mails });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await e.search("even");
  await flush();
  const rows = byClass(e, "mail-work-row");
  assert.equal(rows.length, 1100);
  assert.equal(rows[0].getAttribute("data-id"), uid(40000 + 2198));
  assert.equal(e.cursor, null);
  await e.search("odd");
  await flush();
  assert.equal(byClass(e, "mail-work-row").length, 1100);
  await e.search("u");
  assert.ok(ends(api).filter((c) => c.path.includes("&q=u&")).every((c) => c.path.includes(`limit=${END_PAGE}&offset=`)));
  assert.equal(byClass(e, "mail-work-row")[0].getAttribute("data-id"), uid(40000 + 2199));
  assert.equal(textOf(byClass(e, "mail-work-partial")[0]), `Showing the ${CAP} most recent mails found; load more for older ones.`);
});

test("reading a mail: header, Markdown through the frame's sanitizer, attachments, sources, protection", async () => {
  const api = server({ texts: { [`${M(1)}:md`]: `Hello ${EVIL}` } });
  const e = await mount("mail-work", { api });
  const seen = [];
  e.renderMd = (md) => { seen.push(md); const p = document.createElement("p"); p.append(md); return p; };
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[0]);
  const read = byClass(e, "mail-work-read")[0];
  assert.match(textOf(byClass(read, "mail-work-head")[0]), /FromAnna <anna@example\.org>Tooffice@example\.orgCcbob@example\.org/);
  // the Markdown went to the renderer as text, never into the page as HTML
  assert.deepEqual(seen, [`Hello ${EVIL}`]);
  assert.equal(byTag(read, "base-protected-by")[0].getAttribute("room"), PROT);
  const link = byTag(byClass(read, "mail-work-attachments")[0], "a")[0];
  assert.equal(link.getAttribute("href"), `#a=_id&n=o:${ATT}`);
  assert.equal(textOf(link), EVIL);
  assert.match(textOf(byClass(read, "mail-work-sources")[0]), /fetched from the server · office@example\.org · INBOX/);
  // no element came from the hostile text: it stayed text
  for (const x of walk(e)) assert.ok(!["script", "img", "iframe"].includes(x.localName), x.localName);
  // the renderer the page uses by default takes images as their text
  assert.equal(typeof (await mount("mail-work", { api })).renderMd, "function");
});

test("a mail without Markdown shows its plain text in a pre; a hostile subject stays text", async () => {
  const evil = { [M(7)]: mail(M(7), { subject: EVIL, from: "eve@example.org", receivedAt: "2027-01-02T10:00:00Z" }, { parts: [{ type: "mail:Imported", attributes: {} }], texts: ["dms:txt", "dms:html"] }) };
  const api = server({ mails: evil, texts: { [`${M(7)}:txt`]: `plain ${EVIL}` } });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  assert.equal(textOf(byClass(e, "mail-work-open")[0]), EVIL);
  await click(byClass(e, "mail-work-open")[0]);
  const pre = byClass(e, "mail-work-txt")[0];
  assert.equal(pre.localName, "pre");
  assert.deepEqual(pre.children, [`plain ${EVIL}`]);
  // the HTML text of the mail is never asked for
  assert.ok(!api.calls.some((c) => c.path.includes("texts/dms%3Ahtml")));
  for (const x of walk(e)) assert.ok(!["script", "img"].includes(x.localName), x.localName);
});

test("reply takes what reply gives and makes a draft answering the mail", async () => {
  const api = server({
    on: (req) => {
      if (req.path === "/v1/modules/mail/ops/reply") return { body: { to: ["anna@example.org"], subject: "Re: Offer", markdown: "On …, Anna wrote:\n> hi", warnings: [{ error_id: "mail.address_dropped", params: { address: "bad address" } }] } };
      // the new draft, read afterwards (an existing mail of the fake server)
      if (req.path === "/v1/modules/mail/ops/draft") return { body: { mail: M(2), attachments: [] } };
      return undefined;
    },
  });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[0]);
  await click(byClass(e, "mail-work-reply")[0]);
  assert.deepEqual(ops(api, "reply")[0].body, { id: M(1) });
  const form = byTag(e, "mail-compose")[0];
  assert.match(textOf(form), /Left out, not plain addresses: bad address/);
  assert.equal(byClass(form, "mail-compose-input-to")[0].value, "anna@example.org");
  await fire(byClass(form, "mail-compose-input-markdown")[0], "input", { value: "Thanks!\n\nOn …, Anna wrote:\n> hi" });
  await click(byClass(form, "mail-compose-submit")[0]);
  const d = ops(api, "draft")[0];
  assert.deepEqual(d.body, { mailbox: MB, to: ["anna@example.org"], subject: "Re: Offer", markdown: "Thanks!\n\nOn …, Anna wrote:\n> hi", answering: M(1) });
  assert.ok(d.headers["Idempotency-Key"]);
  assert.equal(byTag(e, "mail-compose").length, 0);
  assert.match(textOf(e), /The draft was saved\./);
});

test("reply to all puts the mail's To and Cc into Cc, without the reply's recipients and the mailbox's own address", async () => {
  const row = { to: ["office@example.org", "dora@example.org"], cc: ["Anna@example.org", "bob@example.org"] };
  assert.deepEqual(replyAllCc(row, ["anna@example.org"], ["office@example.org"]), { cc: ["dora@example.org", "bob@example.org"], dropped: [] });
  // entries as headers name them: the address is taken, names with commas and quotes stay whole;
  // what is no plain address is named, not split into pieces
  const named = { to: ["Bob <bob@example.org>", "\"Doe, John\" <john@example.org>", "undisclosed-recipients:;"], cc: ["Send Desk <desk@example.org>", "BOB@example.org"] };
  assert.deepEqual(replyAllCc(named, [], ["desk@example.org"]), { cc: ["bob@example.org", "john@example.org"], dropped: ["undisclosed-recipients:;"] });
  assert.equal(addressOf("a b@x.org"), null);
  const api = server({ on: (req) => (req.path === "/v1/modules/mail/ops/reply" ? { body: { to: ["anna@example.org"], subject: "Re: Offer", markdown: "" } } : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[0]);
  await click(byClass(e, "mail-work-reply-all")[0]);
  const form = byTag(e, "mail-compose")[0];
  assert.equal(byClass(form, "mail-compose-input-cc")[0].value, "bob@example.org");
  assert.equal(form.mode, "replyAll");
});

test("forward calls forward with the recipients, the text and asAttachment", async () => {
  const api = server({ on: (req) => (req.path === "/v1/modules/mail/ops/forward" ? { body: { mail: M(9), forwarded: [ATT] } } : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[0]);
  await click(byClass(e, "mail-work-forward")[0]);
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-to")[0], "input", { value: "carl@example.org; dora@example.org" });
  await fire(byClass(form, "mail-compose-input-markdown")[0], "input", { value: "FYI" });
  await fire(byClass(form, "mail-compose-input-asAttachment")[0], "change", { checked: true });
  await click(byClass(form, "mail-compose-submit")[0]);
  assert.deepEqual(ops(api, "forward")[0].body, { id: M(1), to: ["carl@example.org", "dora@example.org"], additionalText: { md: "FYI" }, asAttachment: true });
});

test("a new mail needs a mailbox; the draft goes to the mailbox chosen", async () => {
  const api = server({ on: (req) => (req.path === "/v1/modules/mail/ops/draft" ? { body: { mail: M(8) } } : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-new")[0]);
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-mailbox")[0], "change", { value: "" });
  await click(byClass(form, "mail-compose-submit")[0]);
  assert.equal(ops(api, "draft").length, 0);
  assert.match(textOf(form), /Choose the mailbox to write from\./);
  await fire(byClass(form, "mail-compose-input-mailbox")[0], "change", { value: MB2 });
  await fire(byClass(form, "mail-compose-input-to")[0], "input", { value: "anna@example.org" });
  await fire(byClass(form, "mail-compose-input-subject")[0], "input", { value: "Hello" });
  await click(byClass(form, "mail-compose-submit")[0]);
  assert.deepEqual(ops(api, "draft")[0].body, { mailbox: MB2, to: ["anna@example.org"], subject: "Hello" });
});

test("a refusal of the server stays in the form, with the line of a protecting room", async () => {
  const api = server({ on: (req) => (req.path === "/v1/modules/mail/ops/draft" ? { status: 403, body: { error_id: "room.protected", description: "the room is protected", params: { room: PROT } } } : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-new")[0]);
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-to")[0], "input", { value: "anna@example.org" });
  await click(byClass(form, "mail-compose-submit")[0]);
  assert.match(textOf(form), /the room is protected/);
  assert.equal(byTag(form, "base-protected-by")[0].getAttribute("room"), PROT);
  assert.equal(byTag(e, "mail-compose").length, 1);
});

test("a draft: Edit writes one order against the version read, Send is the frame's action", async () => {
  const orders = [];
  const api = server({
    texts: { [`${M(2)}:md`]: "Hi Bob" },
    on: (req) => (req.method === "POST" && req.path === "/v1/orders" ? (orders.push(req), { body: {} }) : undefined),
  });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[1]);
  const send = byClass(e, "mail-work-send")[0];
  assert.equal(send.localName, "base-action");
  assert.equal(send.getAttribute("op"), "mail/send");
  assert.deepEqual(JSON.parse(send.getAttribute("params")), { id: M(2) });
  assert.equal(send.getAttribute("data-confirm-label"), "mail-ui-confirm-send");
  assert.equal(byClass(e, "mail-work-reply").length, 0);
  await click(byClass(e, "mail-work-edit")[0]);
  const form = byTag(e, "mail-compose")[0];
  assert.equal(byClass(form, "mail-compose-input-markdown")[0].value, "Hi Bob");
  await fire(byClass(form, "mail-compose-input-cc")[0], "input", { value: "carl@example.org" });
  await fire(byClass(form, "mail-compose-input-subject")[0], "input", { value: "" });
  await click(byClass(form, "mail-compose-submit")[0]);
  assert.deepEqual(orders[0].body, {
    ops: [
      { op: "update", id: M(2), types: { "mail:Mail": { to: ["bob@example.org"], cc: ["carl@example.org"], bcc: null, subject: null, recipients: ["bob@example.org", "carl@example.org"] }, "dms:Document": { title: NO_SUBJECT } } },
    ],
    expectVersions: { [M(2)]: 4 },
  });
  // after the action ran the list and the mail are read again
  const before = api.calls.length;
  byClass(e, "mail-work-send")[0].dispatchEvent({ type: "done", detail: { mail: M(2), state: "waiting" } });
  await flush();
  assert.ok(api.calls.length > before);
});

test("a conflict while editing keeps the text and says so", async () => {
  let all5 = false, ok = false;
  const api = server({ texts: { [`${M(2)}:md`]: "Hi" }, on: (req) => {
    if (req.path === "/v1/orders") return ok ? { body: {} } : { status: 409, body: { error_id: "version.changed", description: "changed" } };
    if (all5 && req.method === "GET" && req.path === `/v1/objects/${M(2)}`) return { body: { id: M(2), _version: 5, texts: ["dms:md"], parts: [{ type: "mail:Mail", attributes: { subject: "Draft to Bob", to: ["bob@example.org"], sendStatus: "draft" } }, { type: "dms:Document", attributes: { title: "Draft to Bob" } }] } };
    return undefined;
  } });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[1]);
  await click(byClass(e, "mail-work-edit")[0]);
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-markdown")[0], "input", { value: "Hi, new" });
  await click(byClass(form, "mail-compose-submit")[0]);
  assert.match(textOf(form), /Someone else changed the draft meanwhile/);
  assert.equal(form.values.markdown, "Hi, new");
  // read again: the newer version is the base, the values typed stay
  all5 = true;
  await click(byClass(form, "mail-compose-reread")[0]);
  assert.equal(form.values.version, 5);
  assert.equal(form.values.markdown, "Hi, new");
  assert.match(textOf(form), /your changes are kept/);
  assert.equal(byClass(form, "mail-compose-reread").length, 0);
  ok = true;
  await click(byClass(form, "mail-compose-submit")[0]);
  const last = api.calls.filter((c) => c.path === "/v1/orders").at(-1);
  assert.deepEqual(last.body.expectVersions, { [M(2)]: 5 });
  assert.deepEqual(last.body.ops[1], { op: "text", id: M(2), textType: "dms:md", content: "Hi, new" });
});

test("read again after a conflict: what one did not change takes the newer version, one's own changes stay, both sides are named", async () => {
  const texts = { [`${M(2)}:md`]: "Hi" };
  let newer = false, ok = false;
  const api = server({ texts, on: (req) => {
    if (req.path === "/v1/orders") return ok ? { body: {} } : { status: 409, body: { error_id: "version.changed", description: "changed" } };
    // meanwhile someone else added a recipient, dropped the Cc and rewrote the text
    if (newer && req.method === "GET" && req.path === `/v1/objects/${M(2)}`) return { body: { id: M(2), _version: 6, texts: ["dms:md"],
      parts: [{ type: "mail:Mail", attributes: { subject: "Draft to Bob", to: ["bob@example.org", "dora@example.org"], sendStatus: "draft" } }, { type: "dms:Document", attributes: { title: "Draft to Bob" } }] } };
    return undefined;
  } });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await e.read(M(2));
  await click(byClass(e, "mail-work-edit")[0]);
  const form = byTag(e, "mail-compose")[0];
  assert.match(textOf(byTag(form, "h3")[0]), /Edit draft: Draft to Bob/);
  // here only the subject changes
  await fire(byClass(form, "mail-compose-input-subject")[0], "input", { value: "Offer for Bob" });
  await click(byClass(form, "mail-compose-submit")[0]);
  newer = true;
  texts[`${M(2)}:md`] = "Hi Bob and Dora";
  await click(byClass(form, "mail-compose-reread")[0]);
  assert.deepEqual(form.values.to, ["bob@example.org", "dora@example.org"]);
  assert.equal(form.values.markdown, "Hi Bob and Dora");
  assert.equal(form.values.subject, "Offer for Bob");
  // the fields show the newer values, not the old ones
  assert.equal(byClass(form, "mail-compose-input-to")[0].value, "bob@example.org, dora@example.org");
  assert.equal(byClass(form, "mail-compose-input-markdown")[0].value, "Hi Bob and Dora");
  assert.doesNotMatch(textOf(form), /Changed there and here/);
  ok = true;
  await click(byClass(form, "mail-compose-submit")[0]);
  const last = api.calls.filter((c) => c.path === "/v1/orders").at(-1).body;
  assert.deepEqual(last.expectVersions, { [M(2)]: 6 });
  assert.deepEqual(last.ops[0].types["mail:Mail"], { to: ["bob@example.org", "dora@example.org"], cc: null, bcc: null, subject: "Offer for Bob", recipients: ["bob@example.org", "dora@example.org"] });
  // the other person's text is not written back over itself
  assert.equal(last.ops.length, 1);
  // a text changed on both sides: one's own stays and the form says so
  ok = false; newer = false;
  await e.read(M(2));
  await click(byClass(e, "mail-work-edit")[0]);
  const f2 = byTag(e, "mail-compose")[0];
  assert.equal(f2.values.markdown, "Hi Bob and Dora");
  await fire(byClass(f2, "mail-compose-input-markdown")[0], "input", { value: "Mine" });
  await click(byClass(f2, "mail-compose-submit")[0]);
  newer = true;
  texts[`${M(2)}:md`] = "Theirs";
  await click(byClass(f2, "mail-compose-reread")[0]);
  assert.equal(f2.values.markdown, "Mine");
  assert.equal(f2.values.readMarkdown, "Theirs");
  assert.match(textOf(f2), /Changed there and here: Text;/);
});

test("send and take back: the answer and its warnings stay when the mail's state changes", async () => {
  const mails = {
    [M(2)]: mail(M(2), { subject: "Draft to Bob", to: ["bob@example.org"], sendStatus: "draft", receivedAt: "2027-01-01T09:00:00Z" }),
  };
  const api = server({ mails });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await e.read(M(2));
  const send = byClass(e, "mail-work-send")[0];
  // the server placed it: now it carries an order to send
  mails[M(2)].parts.push({ type: "mail:SendOrder", attributes: {} });
  send.dispatchEvent({ type: "done", detail: { mail: M(2), state: "waiting", warnings: ["An image was left out.", { error_id: "mail.cannot_freeze", params: { hint: "ask for freeze" } }, { description: EVIL }] } });
  await flush();
  const read = byClass(e, "mail-work-read")[0];
  assert.match(textOf(read), /being sent/);
  assert.equal(byClass(e, "mail-work-send").length, 0);
  const out = byClass(read, "mail-work-outcome")[0];
  assert.match(textOf(out), /The mail is placed for sending\./);
  assert.deepEqual(byTag(out, "li").map((li) => textOf(li)), ["An image was left out.", "mail.cannot_freeze — ask for freeze", EVIL]);
  for (const x of walk(e)) assert.ok(!["script", "img"].includes(x.localName), x.localName);
  // taken back: a draft again, the answer stays
  mails[M(2)].parts.pop();
  byClass(e, "mail-work-withdraw")[0].dispatchEvent({ type: "done", detail: { mail: M(2), state: "withdrawn" } });
  await flush();
  assert.match(textOf(byClass(e, "mail-work-outcome")[0]), /The sending was taken back\./);
  assert.equal(byClass(e, "mail-work-send").length, 1);
  // a fresh action, not the one that answered
  assert.notEqual(byClass(e, "mail-work-send")[0], send);
  // read again by itself: the answer is gone
  await e.read(M(2));
  assert.equal(byClass(e, "mail-work-outcome").length, 0);
});

test("a forward draft names what goes along when it is sent", async () => {
  const mails = {
    [M(1)]: mail(M(1), { subject: "Offer", from: "anna@example.org", receivedAt: "2027-01-02T10:00:00Z" }, { parts: [{ type: "mail:Imported", attributes: {} }] }),
    [M(6)]: mail(M(6), { subject: "Fwd: Offer", to: ["dora@example.org"], sendStatus: "draft", forwarded: [ATT, M(1), M(99)], receivedAt: "2027-01-03T10:00:00Z" }),
  };
  const api = server({ mails });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  const row = byClass(e, "mail-work-row").find((r) => r.getAttribute("data-id") === M(6));
  assert.equal(textOf(byTag(row, "td")[3]), "3");
  await e.read(M(6));
  const box = byClass(e, "mail-work-forwarded")[0];
  assert.match(textOf(box), /Forwarded with this mail/);
  const links = byTag(box, "a");
  assert.deepEqual(links.map((a) => a.getAttribute("href")), [ATT, M(1), M(99)].map((id) => `#a=_id&n=o:${id}`));
  // named by title or subject, the hostile title as text, one not readable by its id
  assert.deepEqual(links.map((a) => textOf(a)), [EVIL, "Offer", M(99)]);
  for (const x of walk(e)) assert.ok(!["script", "img"].includes(x.localName), x.localName);
});

test("small things: New mail waits while the form is open, the edit refuses what is no plain address, non-ASCII is no plain address, a read in flight does not land in another mailbox", async () => {
  const orders = [];
  const api = server({ texts: { [`${M(2)}:md`]: "Hi" }, on: (req) => (req.path === "/v1/orders" ? (orders.push(req), { body: {} }) : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await e.read(M(2));
  await click(byClass(e, "mail-work-edit")[0]);
  assert.ok(byClass(e, "mail-work-new")[0].hasAttribute("disabled"));
  e.newMail();
  assert.equal(byTag(e, "mail-compose")[0].mode, "edit");
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-to")[0], "input", { value: "Bob <bob@example.org>" });
  await click(byClass(form, "mail-compose-submit")[0]);
  assert.equal(orders.length, 0);
  assert.match(textOf(form), /Not a plain address: Bob, <bob@example\.org>/);
  await click(byClass(form, "mail-compose-cancel")[0]);
  assert.ok(!byClass(e, "mail-work-new")[0].hasAttribute("disabled"));
  assert.equal(addressOf("jörg@example.org"), null);
  assert.equal(addressOf("Jörg <jorg@example.org>"), "jorg@example.org");
  // a mail still being read when another mailbox is chosen is dropped
  let release;
  const slow = server({ on: (req) => (req.path === `/v1/objects/${M(1)}` ? new Promise((r) => { release = r; }).then(() => undefined) : undefined) });
  const w = await mount("mail-work", { api: slow });
  await w.choose(MB);
  const reading = w.read(M(1));
  await flush();
  await w.choose(MB2);
  release();
  await reading;
  await flush();
  assert.equal(w.reading, null);
});

test("a mail being sent offers to take the sending back", async () => {
  const api = server();
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[2]);
  const w = byClass(e, "mail-work-withdraw")[0];
  assert.equal(w.getAttribute("op"), "mail/withdrawSending");
  assert.deepEqual(JSON.parse(w.getAttribute("params")), { id: M(5) });
  assert.equal(byClass(e, "mail-work-send").length + byClass(e, "mail-work-edit").length, 0);
});

test("errors of the server stay in the element: the list, the mailboxes, a mail that cannot be read", async () => {
  let fail = true;
  const api = server({ on: (req) => (fail && req.path.includes("/ends/mails?") ? { status: 403, body: { error_id: "rights.denied", description: "not allowed" } } : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  assert.match(textOf(byClass(e, "mail-work-list")[0]), /not allowed/);
  fail = false;
  await click(byClass(byClass(e, "mail-work-list")[0], "mail-retry")[0]);
  assert.equal(byClass(e, "mail-work-row").length, 3);
  await e.read(uid(999));
  await flush();
  assert.match(textOf(byClass(e, "mail-work-read")[0]), /no such object/);
  const down = await mount("mail-work", { api: fakeApi(() => ({ status: 503, body: { error_id: "server.busy", description: "busy" } })) });
  assert.match(textOf(down), /busy/);
  assert.equal(byClass(down, "mail-retry").length, 1);
});

test("the form's pieces: addresses, empty values, the calls", () => {
  assert.deepEqual(splitAddresses(" a@x.org, b@x.org;A@x.org  c@x.org "), ["a@x.org", "b@x.org", "c@x.org"]);
  const v = composeValues({ mailbox: MB, to: ["a@x.org"] });
  assert.deepEqual(composeCall("new", v), { path: "/v1/modules/mail/ops/draft", body: { mailbox: MB, to: ["a@x.org"] } });
  assert.deepEqual(composeCall("forward", composeValues({ id: M(1), to: ["a@x.org"] })).body, { id: M(1), to: ["a@x.org"], asAttachment: false });
  // answering only for a reply
  assert.equal(composeCall("new", composeValues({ mailbox: MB, answering: M(1) })).body.answering, undefined);
  assert.equal(composeCall("reply", composeValues({ mailbox: MB, answering: M(1) })).body.answering, M(1));
  assert.ok(ApiError);
});

test("edit: only the recipients changed leaves the text alone; a changed text is written, an emptied one ended", async () => {
  const base = composeValues({ id: M(2), version: 4, to: ["bob@example.org"], markdown: "Hi Bob", readMarkdown: "Hi Bob" });
  const opsOf = (v) => composeCall("edit", v).body.ops.map((o) => o.op);
  assert.deepEqual(opsOf({ ...base, cc: ["carl@example.org"] }), ["update"]);
  assert.deepEqual(composeCall("edit", { ...base, markdown: "Hi Bob!" }).body.ops[1], { op: "text", id: M(2), textType: "dms:md", content: "Hi Bob!" });
  assert.deepEqual(composeCall("edit", { ...base, markdown: "" }).body.ops[1], { op: "text", id: M(2), textType: "dms:md", content: null });
  // a draft without a text, left without one: no text op at all
  assert.deepEqual(opsOf({ ...base, markdown: "", readMarkdown: null }), ["update"]);
});

test("edit: when the draft's text cannot be read, the page offers no edit and says why", async () => {
  const api = server({ on: (req) => (req.path === `/v1/objects/${M(2)}/texts/dms%3Amd` ? { status: 502, body: {} } : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[1]);
  assert.equal(byClass(e, "mail-work-edit").length, 0);
  assert.match(textOf(byClass(e, "mail-work-read")[0]), /could not be read/);
  e.edit();
  await flush();
  assert.equal(byTag(e, "mail-compose").length, 0);
  assert.ok(!api.calls.some((c) => c.path === "/v1/orders"));
});

test("the actions follow the state: frozen drafts none, failed Edit and Send, unclear and failing no withdraw; an action stays across drawing", async () => {
  const at = "2027-01-02T10:00:00Z";
  const mails = {
    [M(11)]: mail(M(11), { subject: "frozen draft", sendStatus: "draft", receivedAt: at }, { frozen: true }),
    [M(12)]: mail(M(12), { subject: "failed", sendStatus: "draft", receivedAt: at }, { parts: [{ type: "mail:SendLog", attributes: { outcome: "failed" } }] }),
    [M(13)]: mail(M(13), { subject: "unclear", sendStatus: "draft", receivedAt: at }, { parts: [{ type: "mail:SendOrder", attributes: { unclearAt: at } }] }),
    [M(14)]: mail(M(14), { subject: "failing", sendStatus: "draft", receivedAt: at }, { parts: [{ type: "mail:SendOrder", attributes: {} }, { type: "mail:SendOrderFailure", attributes: {} }] }),
    [M(15)]: mail(M(15), { subject: "not mine", sendStatus: "draft", receivedAt: at }, { _may: { write: false, writeTypes: { "mail:Mail": false } } }),
  };
  const api = server({ mails });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  const count = (cls) => byClass(e, cls).length;
  await e.read(M(11)); await flush();
  assert.equal(count("mail-work-edit") + count("mail-work-send"), 0);
  await e.read(M(12)); await flush();
  assert.equal(count("mail-work-edit"), 1);
  assert.equal(count("mail-work-send"), 1);
  assert.equal(count("mail-work-reply"), 0);
  const send = byClass(e, "mail-work-send")[0];
  // an answer under the action (the warnings of send) stays when the mail is drawn again
  send.answer = { warnings: ["kept"] };
  await e.read(M(12)); await flush();
  assert.equal(byClass(e, "mail-work-send")[0], send);
  await e.read(M(13)); await flush();
  assert.equal(count("mail-work-withdraw"), 0);
  await e.read(M(14)); await flush();
  assert.equal(count("mail-work-withdraw"), 0);
  assert.match(textOf(byClass(e, "mail-work-read")[0]), /sending failed, waiting/);
  // the caller may not write the draft: no edit offered (the server decides anyway)
  await e.read(M(15)); await flush();
  assert.equal(count("mail-work-edit") + count("mail-work-send"), 0);
});

test("a message under one mail is gone when another is read", async () => {
  const api = server({ on: (req) => (req.path === "/v1/modules/mail/ops/reply" ? { status: 403, body: { error_id: "rights.denied", description: "no reply" } } : undefined) });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[0]);
  await click(byClass(e, "mail-work-reply")[0]);
  assert.match(textOf(byClass(e, "mail-work-read")[0]), /no reply/);
  await click(byClass(e, "mail-work-open")[1]);
  assert.doesNotMatch(textOf(byClass(e, "mail-work-read")[0]), /no reply/);
});

test("the form keeps its key for the same values after no answer or a gateway's 502/503/504, spends it on a refusal, and changed values get a new one", async () => {
  let reply = () => { throw new TypeError("network down"); };
  const keys = [];
  const api = fakeApi((req) => {
    if (req.path === "/v1/modules/mail/ops/draft") { keys.push(req.headers["Idempotency-Key"]); return reply(); }
    return undefined;
  });
  const c = document.createElement("mail-compose");
  document.connect(c);
  Object.assign(c, { api, t, mailboxes: [{ id: MB, name: "Office" }] });
  c.start("new", { mailbox: MB, to: ["anna@example.org"] });
  await c.submit();
  reply = () => ({ status: 502, body: {} });
  await c.submit();
  reply = () => ({ status: 504, body: {} });
  await c.submit();
  assert.equal(new Set(keys).size, 1, "the same values go with the same key");
  reply = () => ({ status: 503, body: { error_id: "tenant.syncing", description: "syncing" } });
  await c.submit();
  assert.equal(keys[3], keys[0], "the refused call still went with the kept key");
  reply = () => ({ status: 503, body: {} });
  await c.submit();
  assert.notEqual(keys[4], keys[3], "a 503 with an error id spent the key");
  c.values.subject = "changed";
  await c.submit();
  assert.notEqual(keys[5], keys[4], "changed values get a new key");
});

test("the counts are read a few mailboxes at a time, and the page has at most four calls open, the counts included", async () => {
  let running = 0, most = 0, counting = 0, mostCounting = 0;
  const ids = Array.from({ length: 10 }, (_, i) => uid(500 + i));
  const mails = {};
  for (let i = 0; i < 300; i++) mails[uid(70000 + i)] = { id: uid(70000 + i), _version: 1, parts: [{ type: "mail:Mail", attributes: { subject: `m ${i}` } }], references: { mailbox: [ids[0]] } };
  const api = fakeApi(async (req) => {
    running++; most = Math.max(most, running);
    const count = req.path.includes("/eval?");
    if (count) { counting++; mostCounting = Math.max(mostCounting, counting); }
    try {
      await new Promise((r) => setTimeout(r, 1));
      if (req.path.startsWith("/v1/types/mail%3AMailbox/objects")) return { body: ids.map((id) => ({ id })) };
      if (req.path === "/v1/objects/batch") return { body: { objects: req.body.ids.map((id) => mails[id] ?? mailbox(id, { name: id })).filter(Boolean) } };
      if (count) return { body: [req.path.includes(ids[0]) ? 300 : 2] };
      if (req.path.includes(`/${ids[0]}/ends/mails`)) return { body: Object.keys(mails).map((id) => ({ id })) };
      if (req.path.includes("/ends/mails")) return { body: [] };
      return undefined;
    } finally {
      running--;
      if (count) counting--;
    }
  });
  const e = await mount("mail-work", { api });
  await flush(80);
  assert.equal(byClass(e, "mail-work-count").length, 10);
  assert.equal(e.rows.length, 300);
  assert.equal(CALLS_PARALLEL, 4);
  // the counts, the list's count and its batches of mails share the page's four places
  assert.ok(most <= CALLS_PARALLEL && mostCounting > 1, `at most ${CALLS_PARALLEL} calls at once (${most}), counts ${mostCounting}`);
  assert.ok(mostCounting <= COUNT_PARALLEL);
});

test("the page's Markdown goes through the frame's renderMarkdown with images as text; where it cannot run, the text stays text", async () => {
  assert.deepEqual(MD_OPTIONS, { wiki: false, images: "text" });
  // the test DOM has no window for the frame's sanitizer (DOMPurify): renderMarkdown throws here,
  // and the page shows the Markdown as plain text instead of anything unsanitized
  const api = server({ texts: { [`${M(1)}:md`]: `![x](https://tracker.example/p.png) [l](javascript:alert(1)) ${EVIL}` } });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[0]);
  const body = byClass(e, "mail-work-md")[0];
  assert.equal(byTag(body, "pre").length, 1);
  assert.match(textOf(body), /javascript:alert/);
  for (const x of walk(e)) assert.ok(!["script", "img", "a"].includes(x.localName) || x.getAttribute("href")?.startsWith("#"), x.localName);
});

test("choosing another mail or mailbox closes an open form, and asks first when it holds changes", async () => {
  const api = server({ texts: { [`${M(2)}:md`]: "Hi" } });
  const e = await mount("mail-work", { api });
  const asked = [];
  let answer = false;
  e.ask = (q) => { asked.push(q); return answer; };
  await e.choose(MB);
  await click(byClass(e, "mail-work-open")[1]);
  // an untouched form closes without a question
  await click(byClass(e, "mail-work-edit")[0]);
  assert.equal(byTag(e, "mail-compose").length, 1);
  await click(byClass(e, "mail-work-open")[0]);
  assert.equal(byTag(e, "mail-compose").length, 0);
  assert.equal(asked.length, 0);
  assert.equal(e.reading.row.id, M(1));
  // a form with changes: the person says no, the form and the mail shown stay
  e.newMail();
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-subject")[0], "input", { value: "Hello" });
  await click(byClass(e, "mail-work-open")[1]);
  assert.deepEqual(asked, ["Discard the changes in the open form?"]);
  assert.equal(byTag(e, "mail-compose").length, 1);
  assert.equal(byClass(form, "mail-compose-input-subject")[0].value, "Hello");
  assert.equal(e.reading.row.id, M(1));
  await e.choose(MB2);
  assert.equal(asked.length, 2);
  assert.equal(e.mailbox, MB);
  assert.equal(byTag(e, "mail-compose").length, 1);
  // the same mail again, or the mailbox chosen, asks nothing
  await click(byClass(e, "mail-work-open")[0]);
  await e.choose(MB);
  assert.equal(asked.length, 2);
  assert.equal(byTag(e, "mail-compose").length, 1);
  // yes: the form closes and the other mailbox is shown; nothing was saved
  answer = true;
  await e.choose(MB2);
  assert.equal(asked.length, 3);
  assert.equal(e.mailbox, MB2);
  assert.equal(byTag(e, "mail-compose").length, 0);
  assert.ok(!byClass(e, "mail-work-new")[0].hasAttribute("disabled"));
  assert.equal(ops(api, "draft").length, 0);
  // a question answered later (a dialog of the page) is awaited; a failure is no
  e.newMail();
  await fire(byClass(byTag(e, "mail-compose")[0], "mail-compose-input-subject")[0], "input", { value: "x" });
  e.ask = () => Promise.reject(new Error("closed"));
  await e.choose(MB);
  assert.equal(e.mailbox, MB2);
  let release;
  e.ask = () => new Promise((r) => { release = r; });
  const choosing = e.choose(MB);
  await flush(5);
  assert.equal(e.mailbox, MB2);
  release(true);
  await choosing;
  assert.equal(e.mailbox, MB);
  assert.equal(byTag(e, "mail-compose").length, 0);
});

test("leaving a form whose save is under way waits for its answer; a late answer of an earlier opening is dropped", async () => {
  let release = null, status = 200;
  const api = server({ texts: { [`${M(2)}:md`]: "Hi" }, on: (req) => (req.path === "/v1/orders"
    ? new Promise((r) => { release = r; }).then(() => (status === 200 ? { body: {} } : { status, body: { error_id: "version.changed", description: "changed" } }))
    : undefined) });
  const e = await mount("mail-work", { api });
  const asked = [];
  e.ask = (q) => { asked.push(q); return false; };
  await e.choose(MB);
  await e.read(M(2));
  await click(byClass(e, "mail-work-edit")[0]);
  const form = byTag(e, "mail-compose")[0];
  await fire(byClass(form, "mail-compose-input-subject")[0], "input", { value: "Saved" });
  const saving = form.submit();
  await flush(5);
  assert.ok(form.busy);
  // another mail is chosen while the save runs: nothing is closed or asked until it answered
  const opening = e.open(M(1));
  await flush(5);
  assert.equal(byTag(e, "mail-compose").length, 1);
  assert.equal(asked.length, 0);
  release();
  assert.equal(await saving, true);
  await opening;
  await flush(20);
  // saved: the form closed, the mail chosen is shown, not the saved draft
  assert.equal(asked.length, 0);
  assert.equal(byTag(e, "mail-compose").length, 0);
  assert.equal(e.reading.row.id, M(1));
  // a save that fails keeps the form: then the question comes, and "no" keeps it
  await e.open(M(2));
  await click(byClass(e, "mail-work-edit")[0]);
  await fire(byClass(form, "mail-compose-input-subject")[0], "input", { value: "Again" });
  status = 409;
  const failing = form.submit();
  await flush(5);
  const leaving = e.open(M(1));
  await flush(5);
  release();
  assert.equal(await failing, false);
  await leaving;
  assert.equal(asked.length, 1);
  assert.equal(byTag(e, "mail-compose").length, 1);
  assert.equal(e.reading.row.id, M(2));
  // the form opened again while a save of the earlier opening runs: that answer is dropped
  status = 200;
  let saved = 0;
  form.addEventListener("compose-saved", () => saved++);
  const early = form.submit();
  await flush(5);
  form.start("new", { mailbox: MB });
  release();
  assert.equal(await early, false);
  assert.equal(saved, 0);
  assert.equal(form.mode, "new");
  assert.equal(form.busy, false);
});

test("a reply answered after the mail was left opens no form; a read in flight does not replace the mail a form was opened for", async () => {
  let release = null;
  const api = server({ texts: { [`${M(2)}:md`]: "Hi" }, on: (req) => {
    if (req.path === "/v1/modules/mail/ops/reply") return new Promise((r) => { release = r; }).then(() => ({ body: { to: ["anna@example.org"], subject: "Re: Offer", markdown: "" } }));
    return undefined;
  } });
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await e.read(M(1));
  for (const leave of [() => e.choose(MB2), () => e.open(M(2))]) {
    if (e.reading?.row.id !== M(1)) { await e.choose(MB); await e.read(M(1)); }
    const replying = e.reply(false);
    await flush(5);
    await leave();
    release();
    await replying;
    await flush(5);
    assert.equal(byTag(e, "mail-compose").length, 0);
  }
  // the same mail still shown: the form opens
  await e.choose(MB);
  await e.read(M(1));
  const replying = e.reply(false);
  await flush(5);
  release();
  await replying;
  assert.equal(byTag(e, "mail-compose")[0].mode, "reply");
  e.closeCompose();
  // a read of another mail in flight while a draft's edit is opened: dropped
  let hold = null;
  const slow = server({ texts: { [`${M(2)}:md`]: "Hi" }, on: (req) => (req.path === `/v1/objects/${M(1)}` && hold ? hold.then(() => undefined) : undefined) });
  const w = await mount("mail-work", { api: slow });
  await w.choose(MB);
  await w.read(M(2));
  let go;
  hold = new Promise((r) => { go = r; });
  const reading = w.read(M(1));
  await flush(5);
  await click(byClass(w, "mail-work-edit")[0]);
  go();
  await reading;
  await flush(5);
  assert.equal(w.reading.row.id, M(2));
  assert.equal(byTag(w, "mail-compose")[0].mode, "edit");
});

test("the gate gives a call's place up when it is aborted or has no answer in time", async () => {
  const held = [];
  const inner = (path) => new Promise((resolve) => held.push({ path, resolve }));
  const ok = () => ({ ok: true });
  // aborted while waiting: it leaves the queue, the next call gets the place
  const g = gated(inner, 1, 10_000);
  const first = g("/a");
  const ac = new AbortController();
  const second = g("/b", { signal: ac.signal });
  const third = g("/c");
  await flush(2);
  assert.deepEqual(held.map((h) => h.path), ["/a"]);
  ac.abort();
  await assert.rejects(second, { name: "AbortError" });
  held[0].resolve(ok());
  await first;
  await flush(2);
  assert.deepEqual(held.map((h) => h.path), ["/a", "/c"]);
  // aborted while running: the place is free at once
  const ac2 = new AbortController();
  const running = g("/d", { signal: ac2.signal });
  held[1].resolve(ok());
  await third;
  await flush(2);
  assert.equal(held.at(-1).path, "/d");
  ac2.abort();
  await assert.rejects(running, { name: "AbortError" });
  const after = g("/e");
  await flush(2);
  assert.equal(held.at(-1).path, "/e");
  held.at(-1).resolve(ok());
  await after;
  // no answer in time: the call fails, the place goes on
  const t = gated(inner, 1, 20);
  const hung = t("/hung");
  const next = t("/next");
  await assert.rejects(hung, { name: "TimeoutError" });
  await flush(2);
  assert.equal(held.at(-1).path, "/next");
  held.at(-1).resolve(ok());
  assert.deepEqual(await next, { ok: true });
  // an aborted signal before the call: refused, no place taken
  const gone = new AbortController();
  gone.abort();
  await assert.rejects(g("/x", { signal: gone.signal }), { name: "AbortError" });
});

test("choosing another mailbox gives up the read of the mail left; one question at a time; the timeout text is the page's", async () => {
  let hold = null;
  const base = server({ on: (req) => (req.path === `/v1/objects/${M(1)}` && hold ? hold : undefined) });
  const signals = [];
  const api = (p, init = {}) => { signals.push([p, init.signal]); return base(p, init); };
  api.calls = base.calls;
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  hold = new Promise(() => undefined);
  const reading = e.read(M(1));
  await flush(5);
  const [, signal] = signals.find(([p]) => p === `/v1/objects/${M(1)}`);
  assert.equal(signal.aborted, false);
  await e.choose(MB2);
  assert.equal(signal.aborted, true);
  await reading;
  assert.equal(e.reading, null);
  hold = null;
  // repeated clicks while the question is open: only one question, the later click is ignored
  e.newMail();
  await fire(byClass(byTag(e, "mail-compose")[0], "mail-compose-input-subject")[0], "input", { value: "x" });
  let answer, asked = 0;
  e.ask = () => { asked++; return new Promise((r) => { answer = r; }); };
  const first = e.choose(MB);
  await flush(2);
  await e.choose(MB);
  await e.open(M(1));
  assert.equal(asked, 1);
  answer(true);
  await first;
  assert.equal(e.mailbox, MB);
  assert.equal(byTag(e, "mail-compose").length, 0);
  // the gate's timeout says what the page gives it
  const g = gated(() => new Promise(() => undefined), 1, 10, () => "translated");
  await assert.rejects(g("/x"), { name: "TimeoutError", message: "translated" });
});

test("the direction: a marker in the list and the reading view, a filter by it, origins by name", async () => {
  const o = (attrs) => mailRowOf({ id: M(9), parts: [{ type: "mail:Mail", attributes: attrs }] });
  assert.equal(directionText(t, o({ direction: "in" })), "received");
  assert.equal(directionText(t, o({ direction: "out" })), "sent");
  assert.equal(directionText(t, o({})), "direction unknown");
  assert.equal(directionText(t, o({ direction: "sideways" })), "direction unknown");
  const rows = [o({ direction: "in" }), o({ direction: "out" }), o({})];
  assert.equal(byDirection(rows, "all").length, 3);
  assert.deepEqual(byDirection(rows, "in").map((r) => r.direction), ["in"]);
  assert.deepEqual(byDirection(rows, "out").map((r) => r.direction), ["out"]);
  assert.equal(originText(t, "imap"), "fetched from the server");
  assert.equal(originText(t, "Thunderbird 153.9.0 / i3cm-thunderbird 0.1.96"), "Thunderbird 153.9.0 / i3cm-thunderbird 0.1.96");
  const api = server();
  const e = await mount("mail-work", { api });
  await e.choose(MB);
  await flush();
  const filter = byClass(e, "mail-work-direction-filter")[0];
  assert.ok(filter);
  await fire(filter, "change", { value: "out" });
  await flush();
  assert.deepEqual(byClass(e, "mail-work-row").map((r) => r.getAttribute("data-id")), [M(2)]);
  await fire(filter, "change", { value: "in" });
  await flush();
  assert.deepEqual(byClass(e, "mail-work-row").map((r) => r.getAttribute("data-id")), [M(1)]);
  await fire(filter, "change", { value: "all" });
  await flush();
  assert.equal(byClass(e, "mail-work-row").length, 3);
  // the reading view names it, and the source by the name of its way
  await e.open(M(1));
  await flush();
  assert.match(textOf(byClass(e, "mail-work-head")[0]), /Direction\s*received/);
  assert.match(textOf(byClass(e, "mail-work-sources")[0]), /fetched from the server/);
});
