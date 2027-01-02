// <mail-work>: the work page Mail. On the left the mailboxes the caller reads, with the number
// of their mails; beside them the mails of the mailbox chosen, newest first, with a search and
// "Load more"; below the list the mail chosen: its header, its text (Markdown rendered by the
// frame's sanitizer, or the plain text; never the mail's HTML), its attachments as links to their
// documents, where it was found and the line of a protecting room. Reply, reply to all, forward,
// a new draft and the edit of a draft go through <mail-compose>; sending and taking a sending back
// are the frame's <base-action> on `send` and `withdrawSending`. Choosing another mail or mailbox
// closes an open form (after a save under way ended, and after asking when it holds changes not
// saved). The page's reads (the counts, the list and the mail read) share a limit of
// `CALLS_PARALLEL` calls at a time; a list or a mail left gives up its calls. The server checks
// every call.
import { I3cmElement, el, loadBatches, objectHref, pageHref, renderMarkdown, type Api } from "@i3cm/ui";
import { attrsOf, errorView, getJson, isId, operation, pageStyle, protectedLine, text, type Obj, type T } from "./common.ts";
import { addressOf, type ComposeMode, type ComposeValues, type MailCompose, type Reread } from "./compose.ts";
import { MAILBOX } from "./mailboxes.ts";

export const MAIL = "mail:Mail";
const DOCUMENT = "dms:Document";
const SOURCE = "mail:Source";

export { addressOf };

/** The mails of a mailbox read at once: the most recent links of its end `mails`; beyond them the
 *  page says it shows only part, and "Load more" reads as many older ones. */
export const CAP = 2000;
/** Positions of the end listed per request (ids only; the kernel's most for a list). */
export const END_PAGE = 1000;
/** Mailboxes read per request, and the most requests. */
const MAILBOX_PAGE = 500;
const MAILBOX_PAGES = 10;

/** The state of a mail as the list shows it. */
export type MailState = "draft" | "sending" | "failing" | "unclear" | "sent" | "failed" | "received" | "other";

/** An object of `POST /v1/objects/batch` with `references: true` (the fields read here). */
export interface RefObj extends Obj {
  frozen?: unknown;
  texts?: unknown;
  references?: Record<string, unknown>;
  referencesTruncated?: unknown;
}

/** A mailbox of the list on the left. */
export interface MailboxEntry { id: string; name: string; account: string; sendFrom: string; smtpAccount: string; count: number | null }

/** The most calls the page has open at the same time: the counts of the mailboxes, the list and
 *  the mail read share them. */
export const CALLS_PARALLEL = 4;
/** Mailboxes counted at the same time. */
export const COUNT_PARALLEL = 4;
/** Batches of mails read at the same time. */
export const BATCH_PARALLEL = 4;
/** The most `mails.count()` tells: the kernel evaluates a path over at most as many objects of an
 *  end, so a count of this many means "at least this many". */
export const COUNT_LIMIT = 1000;

/** How long a call of the page may go without an answer before its place is given up. */
/** Above the frame's own wait of up to 60 s on a 503 with Retry-After (an upgrade). */
export const CALL_TIMEOUT_MS = 90_000;

const givenUp = (why: string, name: string) => Object.assign(new Error(why), { name });

/**
 * `api` with at most `n` calls open at a time; further calls wait in turn. A call's place is free
 * again once its answer came, it failed, its `signal` (in the call's `init`) aborted it (a waiting
 * call then leaves the queue), or it had no answer within `timeoutMs`. The call itself is handed
 * an own signal that aborts with the caller's and at the timeout, for an `api` that passes it on
 * to `fetch`.
 */
export function gated(api: Api, n: number, timeoutMs = CALL_TIMEOUT_MS, timeoutText: () => string = () => "no answer in time"): Api {
  let open = 0;
  const waiting: Array<() => void> = [];
  const release = () => {
    // the place goes to the next call waiting, else it is free
    const next = waiting.shift();
    if (next) next(); else open--;
  };
  return (async (path: string, init: RequestInit = {}) => {
    const signal = init.signal ?? null;
    if (signal?.aborted) throw givenUp("the call was given up", "AbortError");
    if (open < n) open++;
    else {
      await new Promise<void>((resolve, reject) => {
        const onAbort = () => {
          const i = waiting.indexOf(go);
          if (i >= 0) waiting.splice(i, 1);
          reject(givenUp("the call was given up", "AbortError"));
        };
        const go = () => { signal?.removeEventListener("abort", onAbort); resolve(); };
        signal?.addEventListener("abort", onAbort, { once: true });
        waiting.push(go);
      });
    }
    const own = typeof AbortController === "function" ? new AbortController() : null;
    const onAbort = () => own?.abort();
    signal?.addEventListener("abort", onAbort, { once: true });
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const ends: Array<Promise<Response>> = [
        api(path, own ? { ...init, signal: own.signal } : init),
        new Promise<never>((_, reject) => { timer = setTimeout(() => { own?.abort(); reject(givenUp(timeoutText(), "TimeoutError")); }, timeoutMs); }),
      ];
      if (signal) ends.push(new Promise<never>((_, reject) => signal.addEventListener("abort", () => reject(givenUp("the call was given up", "AbortError")), { once: true })));
      return await Promise.race(ends);
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
      release();
    }
  }) as Api;
}

/** `api` whose calls carry `signal` (to give them up, `gated`). */
const withSignal = (api: Api, signal: AbortSignal): Api => ((path: string, init: RequestInit = {}) => api(path, { ...init, signal })) as Api;

/** A count as shown: exact below the limit, else "1000+". */
export const countText = (n: number): string => (n >= COUNT_LIMIT ? `${COUNT_LIMIT}+` : String(n));

/** A mail as the list and the reading view show it. */
export interface MailRow {
  id: string;
  version: number | null;
  date: string;
  from: string;
  sender: string;
  to: string[];
  cc: string[];
  bcc: string[];
  subject: string;
  attachments: number;
  attachmentsMore: boolean;
  state: MailState;
  frozen: boolean;
  mailbox: string | null;
  folder: string;
  /** Whether the mail was received (`in`) or sent or written here (`out`), as the module stored it
   *  (`direction`); empty where it is not known (a mail stored before 0.27.0). */
  direction: "in" | "out" | "";
  /** What `forward` named to go along when the draft is sent (`forwarded`). */
  forwarded: string[];
  /** Whether the caller may write the mail (`_may` of `GET /v1/objects/{id}`, its part
   *  `mail:Mail` first); null where the answer does not say. Only a display aid. */
  mayWrite: boolean | null;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");
const list = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
const refs = (o: RefObj, end: string): string[] => list(o.references?.[end]);

/** Whether the object carries a type part. */
const has = (o: Obj, type: string): boolean => !!o.parts?.some((p) => p.type === type);

/**
 * The state of a mail from its parts: an order to send (`mail:SendOrder`) makes it "sending", or
 * "unclear" while its last attempt was unclear, "failing" while its failure hangs; else its send log (`mail:SendLog`) or the
 * `sendStatus` of earlier versions tells "sent" or "failed"; a received mail (`mail:Imported`)
 * is "received"; a draft is "draft". Whether it is frozen is shown beside it.
 */
export function stateOf(o: Obj): MailState {
  const order = attrsOf(o, "mail:SendOrder"), log = attrsOf(o, "mail:SendLog"), m = attrsOf(o, MAIL);
  if (has(o, "mail:SendOrder")) {
    if (order.unclearAt != null) return "unclear";
    // the kernel's failure of the order hangs: decided in the failure list, not withdrawn here
    return has(o, "mail:SendOrderFailure") || order.failedAt != null ? "failing" : "sending";
  }
  if (log.outcome === "sent" || m.sendStatus === "sent") return "sent";
  if (log.outcome === "unclear") return "unclear";
  if (m.sendStatus === "queued") return "sending";
  if (has(o, "mail:Imported")) return "received";
  if (log.outcome === "failed" || m.sendStatus === "failed") return "failed";
  if (m.sendStatus === "draft" || m.sendStatus === "cancelled") return "draft";
  return "other";
}

/** `_may` of a mail read with `GET /v1/objects/{id}`: its part `mail:Mail`, else `write`; null
 *  where the answer does not say (batches send none). */
function mayWriteOf(o: Obj): boolean | null {
  const byType = o._may?.writeTypes?.[MAIL];
  if (typeof byType === "boolean") return byType;
  const w = o._may?.write;
  return typeof w === "boolean" ? w : null;
}

/** A mail as read (with its references where the batch gave them). */
export function mailRowOf(o: RefObj): MailRow {
  const m = attrsOf(o, MAIL), d = attrsOf(o, DOCUMENT);
  const get = (k: string) => str(m[k]) || str(d[k]);
  const state = stateOf(o);
  // a draft shows the subject the views edit (`title`), which `send` takes
  const title = get("title");
  const subject = state === "draft" && title && title !== "(no subject)" ? title : get("subject") || (title === "(no subject)" ? "" : title);
  const atts = refs(o, "attachments");
  const truncated = Array.isArray(o.referencesTruncated) && o.referencesTruncated.includes("attachments");
  const mb = refs(o, "mailbox");
  const forwarded = list(m.forwarded).filter(isId);
  return {
    id: String(o.id ?? ""),
    version: typeof o._version === "number" ? o._version : null,
    date: get("sentAt") || get("receivedAt"),
    from: get("from"),
    sender: get("sender"),
    to: list(m.to), cc: list(m.cc), bcc: list(m.bcc),
    subject,
    // what a forward draft sends along counts as its attachments
    attachments: atts.length + forwarded.length,
    attachmentsMore: truncated,
    state,
    frozen: o.frozen === true,
    mailbox: mb[0] ?? null,
    folder: get("folder"),
    direction: m.direction === "in" || m.direction === "out" ? m.direction : "",
    forwarded,
    mayWrite: mayWriteOf(o),
  };
}

/** Whether a mail is a draft the page offers to edit and send: a draft, or one whose sending
 *  failed (`send` takes both), not frozen. */
const editable = (r: MailRow) => (r.state === "draft" || r.state === "failed") && !r.frozen && r.mayWrite !== false;

/** Whether a mail is a draft or failed (then it is not answered or forwarded here). */
const unsent = (r: MailRow) => r.state === "draft" || r.state === "failed";

/** Whether a mail goes out from the mailbox (a draft, or placed, sent or failed). */
const outgoing = (r: MailRow) => r.state !== "received" && r.state !== "other";

/** Objects with their references, in batches of 50 (the kernel's limit with `references`), a few
 *  batches at a time, in the order of the ids whatever order the answers come in; ids not
 *  answered are left out. */
async function loadWithRefs(api: Api, ids: string[]): Promise<RefObj[]> {
  const byId = new Map<string, RefObj>();
  const chunks: string[][] = [];
  for (let i = 0; i < ids.length; i += 50) chunks.push(ids.slice(i, i + 50));
  let next = 0;
  const worker = async () => {
    while (next < chunks.length) {
      const chunk = chunks[next++];
      const r = await api("/v1/objects/batch", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ids: chunk, references: true }) });
      const answer = (await r.json()) as { objects?: RefObj[] };
      for (const o of answer?.objects ?? []) if (typeof o?.id === "string") byId.set(o.id.toLowerCase(), o);
    }
  };
  await Promise.all(Array.from({ length: Math.min(BATCH_PARALLEL, chunks.length) }, worker));
  return ids.map((id) => byId.get(id.toLowerCase())).filter((o): o is RefObj => !!o);
}

/** Newest first (`sentAt`, else `receivedAt`; without a date last), ties by id. */
export function sortRows(rows: MailRow[]): MailRow[] {
  const at = (r: MailRow) => { const n = Date.parse(r.date); return Number.isNaN(n) ? -Infinity : n; };
  return rows.sort((a, b) => at(b) - at(a) || a.id.localeCompare(b.id));
}

/** Where the list of a mailbox stands: the ids of its end found but not read yet (oldest first),
 *  and the position of the end from which on every link was listed. */
export interface EndCursor { older: string[]; start: number }

/** Whether older mails than those read are left. */
export const hasOlder = (c: EndCursor | null): boolean => !!c && (c.older.length > 0 || c.start > 0);

/** The ids at the end `mails` from position `from` up to `to` (null: to its end), in link order.
 *  Positions count every link, unreadable ones too, which are left out after paging: a short or
 *  empty page is not the end, only a missing `I3cm-Next` is. */
async function endIds(api: Api, mailbox: string, q: string, from: number, to: number | null): Promise<string[]> {
  const ids: string[] = [];
  let at = from;
  while (to == null || at < to) {
    let path = `/v1/objects/${encodeURIComponent(mailbox)}/ends/mails?limit=${to == null ? END_PAGE : Math.min(END_PAGE, to - at)}&offset=${at}`;
    if (q.trim()) path += `&q=${encodeURIComponent(q.trim())}&prefix=true`;
    const r = await api(path);
    const found = (await r.json()) as Array<{ id?: unknown }>;
    ids.push(...(Array.isArray(found) ? found : []).map((x) => x?.id).filter(isId));
    const n = r.headers?.get?.("I3cm-Next");
    const next = n != null && /^\d+$/.test(n) ? Number(n) : null;
    if (next == null || next <= at) break;
    at = next;
  }
  return ids;
}

/** The number of mails linked to a mailbox that the caller reads (`mails.count()`, evaluated with
 *  the caller's rights, nested mails linked to it included); null when it cannot be read. It is
 *  at most `COUNT_LIMIT`, which means at least that many. */
export async function mailCount(api: Api, mailbox: string): Promise<number | null> {
  try {
    const v = (await getJson(api, `/v1/objects/${encodeURIComponent(mailbox)}/eval?expr=${encodeURIComponent("mails.count()")}`)) as unknown[];
    const n = Array.isArray(v) ? v[0] : null;
    return typeof n === "number" && n >= 0 ? n : null;
  } catch { return null; }
}

/**
 * The most recent part of a mailbox's list: its end `mails` (every mail linked to it that the
 * caller reads, the search slot with `q`) is in the order of its links, oldest first. Without a
 * search the page counts them (`mails.count()`) and, for an exact count (below `COUNT_LIMIT`),
 * lists from `count - CAP` to the end; the count leaves unreadable links out and positions do
 * not, so this starts early enough, and when fewer than `CAP` come it lists further back. A count
 * at the limit or a search lists the ids from the start to the end. `total` is the exact count
 * (null with a search or at the limit). The last
 * `CAP` ids are read in batches with their references, mails that are part of another mail left
 * out; the page sorts them by date. With `cursor` it goes on with the older ones.
 */
export async function mailWindow(api: Api, mailbox: string, q: string, cursor: EndCursor | null): Promise<{ rows: MailRow[]; cursor: EndCursor; total: number | null }> {
  let ids: string[], start: number, total: number | null = null;
  if (cursor) { ids = [...cursor.older]; start = cursor.start; }
  else {
    const n = q.trim() ? null : await mailCount(api, mailbox);
    total = n != null && n < COUNT_LIMIT ? n : null;
    start = total == null ? 0 : Math.max(0, total - CAP);
    ids = await endIds(api, mailbox, q, start, null);
  }
  while (ids.length < CAP && start > 0) {
    const from = Math.max(0, start - Math.max(CAP - ids.length, END_PAGE));
    ids = [...(await endIds(api, mailbox, q, from, start)), ...ids];
    start = from;
  }
  const take = ids.slice(-CAP);
  const objects = take.length ? await loadWithRefs(api, take) : [];
  const rows = objects.filter((o) => !refs(o, "carrier").length).map(mailRowOf);
  return { rows, cursor: { older: ids.slice(0, ids.length - take.length), start }, total };
}

/** The mailboxes the caller reads, by name; their counts are read after (`countMailboxes`). */
export async function loadMailboxes(api: Api): Promise<{ boxes: MailboxEntry[]; truncated: boolean }> {
  const ids: string[] = [];
  let after: string | null = null, truncated = false;
  for (let page = 0; ; page++) {
    if (page >= MAILBOX_PAGES) { truncated = true; break; }
    const found = (await getJson(api, `/v1/types/${encodeURIComponent(MAILBOX)}/objects?limit=${MAILBOX_PAGE}${after ? `&after=${encodeURIComponent(after)}` : ""}`)) as Array<{ id?: unknown }>;
    const got = (Array.isArray(found) ? found : []).map((x) => x?.id).filter(isId);
    ids.push(...got);
    if (got.length < MAILBOX_PAGE) break;
    after = got[got.length - 1];
  }
  const objects = ids.length ? await loadBatches<Obj>(api, ids) : [];
  const boxes = objects.map((o) => {
    const a = attrsOf(o, MAILBOX);
    return { id: String(o.id), name: str(a.name), account: str(a.account), sendFrom: str(a.sendFrom), smtpAccount: str(a.smtpAccount), count: null as number | null };
  }).sort((x, y) => (x.name || x.id).localeCompare(y.name || y.id));
  return { boxes, truncated };
}

/** The number of mails of each mailbox (`mailCount`), a few at a time; `each` after every one. */
export async function countMailboxes(api: Api, boxes: MailboxEntry[], each: () => void = () => undefined): Promise<void> {
  let i = 0;
  const worker = async () => {
    while (i < boxes.length) {
      const b = boxes[i++];
      b.count = await mailCount(api, b.id);
      each();
    }
  };
  await Promise.all(Array.from({ length: Math.min(COUNT_PARALLEL, boxes.length) }, worker));
}

/** "Reply to all" besides the recipients of `reply`: the mail's To and Cc as addresses, without
 *  the reply's recipients and the mailbox's own addresses; entries that are no plain address are
 *  named in `dropped`. */
export function replyAllCc(mail: Pick<MailRow, "to" | "cc">, replyTo: string[], own: string[]): { cc: string[]; dropped: string[] } {
  const skip = new Set([...replyTo, ...own].map((a) => (addressOf(a) ?? a).toLowerCase()).filter(Boolean));
  const cc: string[] = [], dropped: string[] = [];
  for (const entry of [...mail.to, ...mail.cc]) {
    const a = addressOf(entry);
    if (!a) { if (entry.trim()) dropped.push(entry.trim()); continue; }
    if (skip.has(a.toLowerCase()) || cc.some((x) => x.toLowerCase() === a.toLowerCase())) continue;
    cc.push(a);
  }
  return { cc, dropped };
}

/** A date of the list in the person's language (the value as it is when it cannot be read). */
export function formatDate(s: string, lang: string | undefined): string {
  const d = new Date(s);
  if (!s || Number.isNaN(d.getTime())) return s;
  try { return d.toLocaleString(lang || undefined, { dateStyle: "medium", timeStyle: "short" }); } catch { return s; }
}

/** The text of a state. */
export function stateText(t: T, r: Pick<MailRow, "state" | "frozen">): string {
  const s = ({
    draft: text(t, "mail-ui-state-draft", "draft"),
    sending: text(t, "mail-ui-state-sending", "being sent"),
    failing: text(t, "mail-ui-state-failing", "sending failed, waiting"),
    unclear: text(t, "mail-ui-state-unclear", "unclear"),
    sent: text(t, "mail-ui-state-sent", "sent"),
    failed: text(t, "mail-ui-state-failed", "failed"),
    received: text(t, "mail-ui-state-received", "received"),
    other: "",
  } as Record<MailState, string>)[r.state];
  const frozen = r.frozen ? text(t, "mail-ui-state-frozen", "frozen") : "";
  return [s, frozen].filter(Boolean).join(" · ");
}

/** The source of a mail as shown (`mail:Source`). */
/** The small marker of a mail's direction: received, sent, or unknown. */
export function directionText(t: T, r: Pick<MailRow, "direction">): string {
  if (r.direction === "in") return text(t, "mail-ui-direction-in", "received");
  if (r.direction === "out") return text(t, "mail-ui-direction-out", "sent");
  return text(t, "mail-ui-direction-unknown", "direction unknown");
}

/** The filter of the list by direction. */
export type DirectionFilter = "all" | "in" | "out";

/** The rows a filter by direction keeps (`direction` alone counts). */
export function byDirection(rows: MailRow[], f: DirectionFilter): MailRow[] {
  return f === "all" ? rows : rows.filter((r) => r.direction === f);
}

/** How a source says where a mail came from: its `origin` as the importer wrote it (its name and
 *  version), the words of earlier versions by their names. */
export function originText(t: T, origin: string): string {
  const words: Record<string, [string, string]> = {
    imap: ["mail-ui-origin-imap", "fetched from the server"],
    import: ["mail-ui-origin-import", "imported from a file"],
    client: ["mail-ui-origin-client", "mail program"],
    send: ["mail-ui-origin-send", "sent here"],
    deposit: ["mail-ui-origin-deposit", "deposited as a draft"],
  };
  const w = words[origin];
  return w ? text(t, w[0], w[1]) : origin;
}

interface SourceRow { origin: string; account: string; path: string; at: string }

/** What the reading view shows of the mail chosen. */
interface Reading {
  row: MailRow;
  protectedBy: string | null;
  md: string | null;
  /** Why the Markdown text could not be read (then the page offers no edit: it would lose it). */
  mdError: unknown;
  txt: string | null;
  attachments: Array<{ id: string; name: string }>;
  attachmentsMore: boolean;
  /** What goes along when the draft is sent (`forwarded`), with the names found. */
  forwarded: Array<{ id: string; name: string }>;
  sources: SourceRow[];
}

type Renderer = (md: string) => Node;

/** Images of a mail as their alternative text: nothing is fetched when it is shown (the frame
 *  takes the option; its declarations do not name it yet). */
export const MD_OPTIONS = { wiki: false, images: "text" };

/** Put children into an element, leaving out those that are not there. */
function put(box: HTMLElement, ...kids: Array<Node | string | null | undefined | false>): void {
  box.replaceChildren(...kids.filter((k): k is Node | string => k != null && k !== false));
}
type Compose = MailCompose & HTMLElement;
type Action = HTMLElement;

export class MailWorkElement extends I3cmElement {
  boxes: MailboxEntry[] = [];
  boxesTruncated = false;
  loaded = false;
  loadError: unknown = null;
  mailbox: string | null = null;
  query = "";
  rows: MailRow[] = [];
  /** Which mails of the list are shown by direction (only among the mails read). */
  directionFilter: DirectionFilter = "all";
  /** Where the older mails of the end `mails` go on (null: nothing older is left). */
  cursor: EndCursor | null = null;
  /** How many mails the mailbox holds that the caller reads (without a search; null: unknown). */
  total: number | null = null;
  /** The search the list shown was read with. */
  private listQuery = "";
  listBusy = false;
  listError: unknown = null;
  reading: Reading | null = null;
  readError: unknown = null;
  message: HTMLElement | null = null;
  /** The Markdown of a mail as the page shows it: the frame's sanitizer, images as their text. */
  renderMd: Renderer = (md) => renderMarkdown(md, MD_OPTIONS);
  private started = false;
  private listGen = 0;
  private readGen = 0;
  /** Counted up when another mail or mailbox is chosen: a late answer does not pull the page back. */
  private viewGen = 0;
  /** Gives up the calls of the list and of the mail read when they are left. */
  private listAbort: AbortController | null = null;
  private readAbort: AbortController | null = null;
  private compose: Compose | null = null;
  /** The actions of the mail shown, kept across drawing so that their answers stay. */
  private actions = new Map<string, Action>();
  private composing = false;
  private listBox: HTMLElement | null = null;
  private readBox: HTMLElement | null = null;
  private boxesBox: HTMLElement | null = null;
  private composeBox: HTMLElement | null = null;
  private toolbar: HTMLElement | null = null;
  /** The question before an open form with changes is closed: true or false, or a Promise of it
   *  (awaited; a failure is no); the browser's confirm by default. */
  ask: (question: string) => boolean | Promise<boolean> = (q) => (typeof globalThis.confirm === "function" ? globalThis.confirm(q) : true);
  private gate: { api: Api; calls: Api } | null = null;

  /** The page's own calls: `api`, at most `CALLS_PARALLEL` at a time. */
  private get calls(): Api {
    if (this.gate?.api !== this.api) this.gate = { api: this.api, calls: gated(this.api, CALLS_PARALLEL, CALL_TIMEOUT_MS,
      () => text(this.t as T, "mail-ui-call-timeout", "The server did not answer in time. Try again.")) };
    return this.gate.calls;
  }

  override update(): void {
    if (!this.api) return;
    if (!this.started) {
      this.started = true;
      this.build();
      void this.loadBoxes();
    }
  }

  private build(): void {
    const t = this.t as T;
    this.boxesBox = el("nav", { class: "mail-work-boxes", "aria-label": text(t, "mail-ui-mailboxes", "Mailboxes") });
    this.toolbar = el("div", { class: "mail-toolbar" });
    this.composeBox = el("div", { class: "mail-work-compose" });
    this.listBox = el("div", { class: "mail-work-list", "aria-live": "polite" });
    this.readBox = el("section", { class: "mail-work-read", "aria-live": "polite" });
    this.replaceChildren(pageStyle(),
      el("h2", {}, text(t, "mail-page-main", "Mail")),
      el("div", { class: "mail-work-grid" }, this.boxesBox,
        el("div", { class: "mail-work-main" }, this.toolbar, this.composeBox, this.listBox, this.readBox)));
    this.drawAll();
  }

  /** Read the mailboxes; the first is chosen; their counts come after they are shown. */
  async loadBoxes(): Promise<void> {
    let counting: Promise<void> | null = null;
    try {
      const { boxes, truncated } = await loadMailboxes(this.calls);
      this.boxes = boxes;
      this.boxesTruncated = truncated;
      this.loadError = null;
    } catch (e) {
      this.loadError = e;
    }
    this.loaded = true;
    const keep = this.mailbox && this.boxes.some((b) => b.id === this.mailbox) ? this.mailbox : null;
    this.mailbox = keep ?? this.boxes[0]?.id ?? null;
    this.drawAll();
    if (!this.loadError) {
      const boxes = this.boxes;
      counting = countMailboxes(this.calls, boxes, () => { if (this.boxes === boxes) this.drawBoxes(); });
    }
    if (this.mailbox) await this.reload();
    await counting;
  }

  /** Close an open form before the page shows something else; a form with changes not saved is
   *  closed only when the person says so (`ask`). False when it stays open. */
  async leaveCompose(): Promise<boolean> {
    if (!this.composing) return true;
    // one leave at a time: a further click while it waits (a save, the question) is ignored
    if (this.leaving) return false;
    this.leaving = true;
    try { return await this.leaveNow(); } finally { this.leaving = false; }
  }

  private leaving = false;

  private async leaveNow(): Promise<boolean> {
    // a save under way is not cut off: its answer is waited for, and a saved form has closed
    if (this.compose?.busy) {
      await this.compose.settled();
      if (!this.composing) return true;
    }
    if (this.compose?.dirty()) {
      let yes = false;
      try { yes = !!(await this.ask(text(this.t as T, "mail-ui-compose-leave", "Discard the changes in the open form?"))); } catch { yes = false; }
      if (!yes) return false;
    }
    if (this.composing) this.closeCompose();
    return true;
  }

  /** Choose a mailbox: its list from the start. An open form closes first (`leaveCompose`). */
  async choose(id: string): Promise<void> {
    if (!this.boxes.some((b) => b.id === id)) return;
    if (id !== this.mailbox && !(await this.leaveCompose())) return;
    this.viewGen++;
    this.mailbox = id;
    // a mail still being read belongs to the mailbox left: its calls are given up
    this.readGen++;
    this.readAbort?.abort();
    this.reading = null;
    this.readError = null;
    this.message = null;
    this.drawAll();
    await this.reload();
  }

  /** A new search in the mailbox chosen. */
  async search(q: string): Promise<void> {
    this.query = q;
    await this.reload();
  }

  /** The list from the start. */
  async reload(): Promise<void> {
    this.rows = [];
    this.cursor = null;
    this.total = null;
    await this.more(true);
  }

  /** The next page of the list ("Load more"). */
  async more(first = false): Promise<void> {
    const mb = this.mailbox;
    if (!mb || (this.listBusy && !first)) return;
    const gen = ++this.listGen;
    this.listBusy = true;
    this.listError = null;
    this.drawList();
    try {
      if (!first && !hasOlder(this.cursor)) { this.listBusy = false; this.drawList(); return; }
      this.listAbort?.abort();
      const ac = new AbortController();
      this.listAbort = ac;
      const { rows, cursor, total } = await mailWindow(withSignal(this.calls, ac.signal), mb, this.query, first ? null : this.cursor);
      if (gen !== this.listGen) return;
      const seen = new Set(this.rows.map((r) => r.id));
      this.rows = sortRows([...this.rows, ...rows.filter((r) => !seen.has(r.id))]);
      this.cursor = hasOlder(cursor) ? cursor : null;
      if (first) { this.total = total; this.listQuery = this.query; }
    } catch (e) {
      if (gen !== this.listGen) return;
      this.listError = e;
    }
    this.listBusy = false;
    this.drawList();
  }

  /** Open a mail of the list: another mail than the one shown closes an open form first. */
  async open(id: string): Promise<void> {
    if (id !== this.reading?.row.id) {
      if (!(await this.leaveCompose())) return;
      this.viewGen++;
    }
    await this.read(id);
  }

  /** Read a mail for the reading view. */
  async read(id: string, message: HTMLElement | null = null): Promise<void> {
    const gen = ++this.readGen;
    this.readError = null;
    if (this.reading?.row.id !== id) this.actions.clear();
    try {
      this.readAbort?.abort();
      const ac = new AbortController();
      this.readAbort = ac;
      const api = withSignal(this.calls, ac.signal);
      const o = (await getJson(api, `/v1/objects/${encodeURIComponent(id)}`)) as RefObj;
      const known = this.rows.find((r) => r.id === id);
      const own = mailRowOf(o);
      const row = { ...own, mailbox: known?.mailbox ?? this.mailbox, attachments: known?.attachments ?? own.forwarded.length, attachmentsMore: known?.attachmentsMore ?? false };
      const texts = list(o.texts);
      // a text the mail has but that cannot be read is a failure, never "no text"
      const textOf = async (type: string): Promise<string | null> => {
        if (!texts.includes(type)) return null;
        return (await api(`/v1/objects/${encodeURIComponent(id)}/texts/${encodeURIComponent(type)}`)).text();
      };
      let md: string | null = null, mdError: unknown = null;
      try { md = await textOf("dms:md"); } catch (e) { mdError = e; }
      const txt = md == null ? await textOf("dms:txt").catch(() => null) : null;
      const ends = async (end: string, limit: number) => {
        const r = await api(`/v1/objects/${encodeURIComponent(id)}/ends/${end}?limit=${limit}`);
        const v = (await r.json()) as Array<{ id?: unknown; displayName?: unknown }>;
        return { items: Array.isArray(v) ? v : [], more: r.headers?.get?.("I3cm-Next") != null };
      };
      const att = await ends("attachments", 100).catch(() => ({ items: [], more: false }));
      const src = await ends("sources", 50).catch(() => ({ items: [], more: false }));
      const srcIds = src.items.map((x) => x?.id).filter(isId);
      const srcObjs = srcIds.length ? await loadBatches<Obj>(api, srcIds).catch(() => [] as Obj[]) : [];
      // what a forward draft sends along: mails or documents, named by their subject or title
      const fwd = row.forwarded.length ? await loadBatches<Obj>(api, row.forwarded).catch(() => [] as Obj[]) : [];
      const fwdName = new Map(fwd.map((f) => [String(f.id).toLowerCase(), str(attrsOf(f, DOCUMENT).title) || str(attrsOf(f, MAIL).subject)]));
      if (gen !== this.readGen) return;
      this.message = message;
      this.reading = {
        row,
        protectedBy: typeof o.protectedBy === "string" && o.protectedBy ? o.protectedBy : null,
        md, mdError, txt,
        attachments: att.items.filter((x) => isId(x?.id)).map((x) => ({ id: String(x.id), name: str(x.displayName) || String(x.id) })),
        attachmentsMore: att.more,
        forwarded: row.forwarded.map((f) => ({ id: f, name: fwdName.get(f.toLowerCase()) || f })),
        sources: srcObjs.map((s) => attrsOf(s, SOURCE)).map((a) => ({ origin: str(a.origin), account: str(a.account), path: str(a.path), at: str(a.at) })),
      };
    } catch (e) {
      if (gen !== this.readGen) return;
      this.reading = null;
      this.readError = e;
      this.message = message;
    }
    this.drawList();
    this.drawRead();
  }

  /** The own addresses of the mailbox chosen (left out of "Reply to all"). */
  private ownAddresses(): string[] {
    const b = this.boxes.find((x) => x.id === this.mailbox);
    // `smtpAccount` is what the module sends from before `account`
    return b ? [b.smtpAccount, b.sendFrom, b.account].filter(Boolean) : [];
  }

  private composeOf(): Compose {
    if (this.compose) return this.compose;
    const c = el("mail-compose") as Compose;
    c.addEventListener("compose-saved", (ev: Event) => {
      const d = ((ev as CustomEvent).detail ?? {}) as { mail?: string | null };
      this.closeCompose();
      const saved = el("p", { class: "mail-done", role: "status" }, text(this.t as T, "mail-ui-compose-saved", "The draft was saved."));
      this.changed(d.mail ? { id: d.mail } : {});
      // the saved draft is shown only while the person has not chosen something else since
      const view = this.viewGen;
      void this.reload().then(() => (d.mail && view === this.viewGen ? this.read(d.mail, saved) : undefined));
    });
    c.addEventListener("compose-cancel", () => this.closeCompose());
    Object.assign(c, { api: this.api, t: this.t, reread: (id: string) => this.reread(id) });
    this.compose = c;
    return c;
  }

  /** A draft read again (after a conflict while editing): its version, recipients, subject and
   *  text; a text that cannot be read fails, so that the edit does not lose it. */
  async reread(id: string): Promise<Reread> {
    const o = (await getJson(this.api, `/v1/objects/${encodeURIComponent(id)}`)) as RefObj;
    const md = list(o.texts).includes("dms:md")
      ? await (await this.api(`/v1/objects/${encodeURIComponent(id)}/texts/${encodeURIComponent("dms:md")}`)).text() : null;
    const r = mailRowOf(o);
    return { version: r.version, to: r.to, cc: r.cc, bcc: r.bcc, subject: r.subject, readMarkdown: md };
  }

  /** Open the form. */
  openCompose(mode: ComposeMode, values: Partial<ComposeValues>, notes: string[] = []): void {
    const c = this.composeOf();
    c.mailboxes = this.boxes.map((b) => ({ id: b.id, name: b.name }));
    this.composing = true;
    this.message = null;
    // a mail still being read would replace the one the form was opened for
    this.readGen++;
    this.readAbort?.abort();
    this.composeBox?.replaceChildren(c);
    c.start(mode, values, notes);
    // the actions of the mail and New mail wait while the form is open
    this.drawToolbar();
    this.drawRead();
  }

  closeCompose(): void {
    this.composing = false;
    this.composeBox?.replaceChildren();
    this.drawToolbar();
    this.drawRead();
  }

  /** "New mail": a draft in the mailbox chosen. */
  newMail(): void {
    if (this.composing) return;
    this.openCompose("new", { mailbox: this.mailbox ?? "" });
  }

  /** Reply or reply to all: `reply` gives the recipients, the subject and the line naming who
   *  wrote (it quotes no text); the draft answers the mail (`answering`). */
  async reply(all: boolean): Promise<void> {
    const r = this.reading?.row;
    if (!r) return;
    const mb = this.mailbox, view = this.viewGen;
    // the answer comes late: only while the same mail of the same mailbox is shown and no form opened
    const still = () => this.reading?.row.id === r.id && this.mailbox === mb && view === this.viewGen && !this.composing;
    try {
      const a = (await operation(this.api, "reply", { id: r.id })) as { to?: unknown; subject?: unknown; markdown?: unknown; warnings?: unknown };
      if (!still()) return;
      const to = list(a.to);
      const warnings = Array.isArray(a.warnings) ? a.warnings as Array<{ error_id?: unknown; params?: { address?: unknown } }> : [];
      const dropped = warnings.filter((w) => w?.error_id === "mail.address_dropped").map((w) => str(w.params?.address)).filter(Boolean);
      const more = all ? replyAllCc(r, to, this.ownAddresses()) : { cc: [], dropped: [] };
      dropped.push(...more.dropped);
      const notes = dropped.length ? [text(this.t as T, "mail-ui-compose-dropped", "Left out, not plain addresses: {list}", { list: dropped.join(", ") })] : [];
      this.openCompose(all ? "replyAll" : "reply", {
        mailbox: r.mailbox ?? this.mailbox ?? "", to, cc: more.cc,
        subject: str(a.subject), markdown: str(a.markdown), answering: r.id,
      }, notes);
    } catch (e) {
      if (!still()) return;
      this.message = errorView(e, this.api);
      this.drawRead();
    }
  }

  /** Forward: `forward` makes the draft with the quote and the attachments. */
  forward(): void {
    const r = this.reading?.row;
    if (r) this.openCompose("forward", { id: r.id, mailbox: "" });
  }

  /** Edit a draft: its recipients, subject and text. */
  edit(): void {
    const v = this.reading;
    if (!v || !editable(v.row) || v.mdError) return;
    this.openCompose("edit", { id: v.row.id, version: v.row.version, to: v.row.to, cc: v.row.cc, bcc: v.row.bcc, subject: v.row.subject, markdown: v.md ?? "", readMarkdown: v.md });
  }

  private actionOf(op: "send" | "withdrawSending", id: string): Action {
    const kept = this.actions.get(`${op}:${id}`);
    if (kept) return kept;
    const t = this.t as T;
    const label = op === "send" ? text(t, "mail-ui-send", "Send") : text(t, "mail-ui-withdraw", "Take the sending back");
    const a = el("base-action", op === "send"
      ? { op: "mail/send", params: JSON.stringify({ id }), appearance: "primary", "data-confirm-label": "mail-ui-confirm-send", confirm: "Send this mail now?", class: "mail-work-send" }
      : { op: "mail/withdrawSending", params: JSON.stringify({ id }), "data-confirm-label": "mail-ui-confirm-withdraw", confirm: "Take the sending of this mail back?", class: "mail-work-withdraw" }, label);
    a.addEventListener("done", (ev: Event) => {
      // the answer goes into the page: the mail's state changes, and the action with it
      const note = this.outcome(op, (ev as CustomEvent).detail);
      this.actions.delete(`${op}:${id}`);
      this.changed({ id });
      void this.reload().then(() => this.read(id, note));
    });
    this.actions.set(`${op}:${id}`, a);
    return a;
  }

  /** What an action answered: that it is done, and its warnings (texts as given, or a warning's
   *  description or id with its hint). */
  outcome(op: "send" | "withdrawSending", answer: unknown): HTMLElement {
    const t = this.t as T;
    const raw = (answer as { warnings?: unknown } | null)?.warnings;
    const warnings = (Array.isArray(raw) ? raw : []).map((w) => {
      if (typeof w === "string") return w;
      const x = (w ?? {}) as { description?: unknown; message?: unknown; error_id?: unknown; params?: { hint?: unknown } };
      const what = str(x.description) || str(x.message) || str(x.error_id);
      const hint = str(x.params?.hint);
      return [what, hint].filter(Boolean).join(" — ");
    }).filter(Boolean);
    return el("div", { class: "mail-done mail-work-outcome", role: "status" },
      el("p", {}, op === "send" ? text(t, "mail-ui-sent-placed", "The mail is placed for sending.") : text(t, "mail-ui-withdrawn", "The sending was taken back.")),
      warnings.length ? el("p", { class: "mail-hint" }, text(t, "mail-ui-warnings", "Warnings:")) : null,
      warnings.length ? el("ul", { class: "mail-work-warnings" }, ...warnings.map((w) => el("li", {}, w))) : null);
  }

  drawAll(): void {
    this.drawBoxes();
    this.drawToolbar();
    this.drawList();
    this.drawRead();
  }

  drawBoxes(): void {
    const box = this.boxesBox, t = this.t as T;
    if (!box) return;
    if (!this.loaded) {
      box.replaceChildren(el("p", { class: "mail-status", "aria-busy": "true" }, text(t, "mail-ui-loading", "Loading…")));
      return;
    }
    if (this.loadError) {
      box.replaceChildren(errorView(this.loadError, this.api),
        el("button", { type: "button", class: "mail-retry", onclick: () => void this.loadBoxes() }, text(t, "mail-ui-retry", "Try again")));
      return;
    }
    if (!this.boxes.length) {
      box.replaceChildren(
        el("p", { class: "mail-status mail-work-no-boxes" }, text(t, "mail-ui-work-no-mailboxes", "You read no mailbox yet.")),
        el("a", { class: "mail-work-own-link", href: pageHref("mail", "my-mailbox") }, text(t, "mail-ui-create-own", "Create my mailbox")));
      return;
    }
    put(box,
      el("h3", {}, text(t, "mail-ui-mailboxes", "Mailboxes")),
      el("ul", { class: "mail-work-box-list" }, ...this.boxes.map((b) => el("li", {},
        el("button", { type: "button", class: "mail-work-box", "data-id": b.id, "aria-current": b.id === this.mailbox ? "true" : false,
          onclick: () => void this.choose(b.id) },
        b.name || b.id, b.count != null ? el("span", { class: "mail-work-count" }, ` (${countText(b.count)})`) : null),
        b.account ? el("span", { class: "mail-hint mail-work-account" }, b.account) : null))),
      this.boxesTruncated ? el("p", { class: "mail-hint" }, text(t, "mail-ui-truncated", "Only the first entries are shown.")) : null);
  }

  drawToolbar(): void {
    const bar = this.toolbar, t = this.t as T;
    if (!bar) return;
    if (!this.mailbox) { bar.replaceChildren(); return; }
    const input = el("input", { type: "search", class: "mail-search mail-work-search", value: this.query,
      "aria-label": text(t, "mail-ui-work-search", "Search mails (subject, sender, text)"), placeholder: text(t, "mail-ui-work-search", "Search mails (subject, sender, text)"),
      oninput: (ev: Event) => { this.query = String((ev.target as HTMLInputElement | null)?.value ?? ""); },
      onkeydown: (ev: Event) => { if ((ev as KeyboardEvent).key === "Enter") { ev.preventDefault?.(); void this.reload(); } } }) as HTMLInputElement;
    input.value = this.query;
    const dir = el("select", { class: "mail-work-direction-filter", "aria-label": text(t, "mail-ui-direction-filter", "Show"),
      onchange: (ev: Event) => {
        const v = String((ev.target as HTMLSelectElement | null)?.value ?? "all");
        this.directionFilter = v === "in" || v === "out" ? v : "all";
        this.drawList();
      } },
    ...(["all", "in", "out"] as const).map((v) => el("option", { value: v, selected: this.directionFilter === v },
      v === "all" ? text(t, "mail-ui-direction-all", "all mails") : v === "in" ? text(t, "mail-ui-direction-received", "received") : text(t, "mail-ui-direction-sent", "sent")))) as HTMLSelectElement;
    dir.value = this.directionFilter;
    bar.replaceChildren(input,
      el("button", { type: "button", class: "mail-work-search-go", onclick: () => void this.reload() }, text(t, "mail-ui-work-search-go", "Search")),
      dir,
      el("button", { type: "button", class: "mail-new mail-work-new", disabled: this.composing, onclick: () => this.newMail() }, text(t, "mail-ui-compose-new", "New mail")));
  }

  drawList(): void {
    const box = this.listBox, t = this.t as T;
    if (!box) return;
    if (!this.mailbox) { box.replaceChildren(); return; }
    const parts: Array<HTMLElement | null> = [];
    const shown = byDirection(this.rows, this.directionFilter);
    if (this.rows.length && !shown.length) {
      parts.push(el("p", { class: "mail-status mail-work-none-shown" }, text(t, "mail-ui-direction-none", "None of the mails shown has this direction.")));
    }
    if (shown.length) {
      const head = el("tr", {}, ...[
        text(t, "mail-ui-col-date", "Date"), text(t, "mail-ui-col-from-to", "From / To"), text(t, "mail-ui-col-subject", "Subject"),
        text(t, "mail-ui-col-attachments", "Attachments"), text(t, "mail-ui-col-state", "State"), text(t, "mail-ui-col-direction", "Direction"),
      ].map((h) => el("th", { scope: "col" }, h)));
      const body = shown.map((r) => el("tr", { class: "mail-work-row", "data-id": r.id, "aria-current": this.reading?.row.id === r.id ? "true" : false },
        el("td", {}, formatDate(r.date, this.lang)),
        el("td", {}, outgoing(r) ? `→ ${r.to.join(", ")}` : (r.sender && r.sender !== r.from ? `${r.sender} <${r.from}>` : r.from)),
        el("td", {}, el("button", { type: "button", class: "mail-work-open", onclick: () => void this.open(r.id) },
          r.subject || text(t, "mail-ui-no-subject", "(no subject)"))),
        el("td", {}, r.attachments ? `${r.attachments}${r.attachmentsMore ? "+" : ""}` : ""),
        el("td", { class: `mail-work-state mail-work-state-${r.state}` }, stateText(t, r)),
        el("td", {}, el("span", { class: `mail-work-direction mail-work-direction-${r.direction || "unknown"}` }, directionText(t, r)))));
      parts.push(el("table", { class: "mail-rows mail-work-table" }, el("thead", {}, head), el("tbody", {}, ...body)));
    } else if (!this.listBusy && !this.listError && this.cursor == null) {
      parts.push(el("p", { class: "mail-status mail-work-empty" }, this.query.trim()
        ? text(t, "mail-ui-work-no-hits", "No mail of this mailbox matches the search.")
        : text(t, "mail-ui-work-empty", "This mailbox holds no mail that you read.")));
    }
    if (this.listError) parts.push(errorView(this.listError, this.api),
      el("button", { type: "button", class: "mail-retry", onclick: () => void (this.rows.length ? this.more() : this.reload()) }, text(t, "mail-ui-retry", "Try again")));
    if (this.listBusy) parts.push(el("p", { class: "mail-status", "aria-busy": "true" }, text(t, "mail-ui-loading", "Loading…")));
    else if (this.cursor != null && !this.listError) {
      // older mails are left: say so, never "no mail"
      const n = this.rows.length;
      parts.push(el("p", { class: "mail-hint mail-work-partial", role: "status" }, this.total != null
        ? text(t, "mail-ui-work-partial", "Showing the {n} most recent of {total} mails of this mailbox; use the search, or load more.", { n, total: this.total })
        : this.listQuery.trim()
          ? text(t, "mail-ui-work-partial-some", "Showing the {n} most recent mails found; load more for older ones.", { n })
          : text(t, "mail-ui-work-partial-recent", "Showing the {n} most recent mails of this mailbox; use the search, or load more.", { n })));
      parts.push(el("button", { type: "button", class: "mail-work-more", onclick: () => void this.more() }, text(t, "mail-ui-load-more", "Load more")));
    }
    put(box, ...parts);
  }

  drawRead(): void {
    const box = this.readBox, t = this.t as T;
    if (!box) return;
    if (this.readError) {
      box.replaceChildren(errorView(this.readError, this.api));
      return;
    }
    const v = this.reading;
    if (!v) { put(box, this.message); return; }
    const r = v.row;
    const facts = (label: string, value: string) => (value ? [el("dt", {}, label), el("dd", {}, value)] : []);
    const from = r.sender && r.sender !== r.from ? `${r.sender} <${r.from}>` : r.from;
    const head = el("dl", { class: "mail-facts mail-work-head" },
      ...facts(text(t, "mail-ui-head-from", "From"), from),
      ...facts(text(t, "mail-ui-head-to", "To"), r.to.join(", ")),
      ...facts(text(t, "mail-ui-head-cc", "Cc"), r.cc.join(", ")),
      ...facts(text(t, "mail-ui-head-bcc", "Bcc"), r.bcc.join(", ")),
      ...facts(text(t, "mail-ui-head-date", "Date"), formatDate(r.date, this.lang)),
      ...facts(text(t, "mail-ui-head-subject", "Subject"), r.subject),
      ...facts(text(t, "mail-ui-col-state", "State"), stateText(t, r)),
      ...facts(text(t, "mail-ui-col-direction", "Direction"), directionText(t, r)));
    let body: Node;
    if (v.mdError) {
      body = el("div", { class: "mail-work-body mail-work-text-failed" },
        el("p", { class: "mail-error" }, text(t, "mail-ui-text-failed", "The text of this mail could not be read; a draft cannot be edited until it is read.")),
        errorView(v.mdError, this.api),
        v.txt != null ? el("pre", { class: "mail-work-txt" }, v.txt) : null);
    } else if (v.md != null) {
      let rendered: Node | null = null;
      try { rendered = this.renderMd(v.md); } catch { rendered = null; }
      body = el("div", { class: "mail-work-body mail-work-md" }, rendered ?? el("pre", {}, v.md));
    } else if (v.txt != null) {
      body = el("pre", { class: "mail-work-body mail-work-txt" }, v.txt);
    } else {
      body = el("p", { class: "mail-status mail-work-body" }, text(t, "mail-ui-no-text", "This mail has no text."));
    }
    const atts = v.attachments.length ? el("section", { class: "mail-work-attachments" },
      el("h4", {}, text(t, "mail-ui-attachments", "Attachments")),
      el("ul", {}, ...v.attachments.map((a) => el("li", {}, el("a", { href: objectHref(a.id) }, a.name)))),
      v.attachmentsMore ? el("p", { class: "mail-hint" }, text(t, "mail-ui-truncated", "Only the first entries are shown.")) : null) : null;
    const forwarded = v.forwarded.length ? el("section", { class: "mail-work-forwarded" },
      el("h4", {}, text(t, "mail-ui-forwarded", "Forwarded with this mail")),
      el("ul", {}, ...v.forwarded.map((f) => el("li", {}, el("a", { href: objectHref(f.id) }, f.name))))) : null;
    const sources = v.sources.length ? el("section", { class: "mail-work-sources" },
      el("h4", {}, text(t, "mail-ui-sources", "Found at")),
      el("ul", {}, ...v.sources.map((s) => el("li", {}, [originText(t, s.origin), s.account, s.path, formatDate(s.at, this.lang)].filter(Boolean).join(" · "))))) : null;
    const actions: HTMLElement[] = [];
    if (!this.composing) {
      if (editable(r)) {
        if (!v.mdError) actions.push(el("button", { type: "button", class: "mail-work-edit", onclick: () => this.edit() }, text(t, "mail-ui-edit-draft", "Edit draft")));
        actions.push(this.actionOf("send", r.id));
      }
      // an unclear attempt is decided with resolveUnclear, which withdrawSending refuses
      if (r.state === "sending") actions.push(this.actionOf("withdrawSending", r.id));
      if (!unsent(r)) {
        actions.push(el("button", { type: "button", class: "mail-work-reply", onclick: () => void this.reply(false) }, text(t, "mail-ui-compose-reply", "Reply")));
        actions.push(el("button", { type: "button", class: "mail-work-reply-all", onclick: () => void this.reply(true) }, text(t, "mail-ui-compose-reply-all", "Reply to all")));
        actions.push(el("button", { type: "button", class: "mail-work-forward", onclick: () => this.forward() }, text(t, "mail-ui-compose-forward", "Forward")));
      }
    }
    put(box,
      el("h3", {}, r.subject || text(t, "mail-ui-no-subject", "(no subject)")),
      protectedLine(v.protectedBy, this.api),
      head,
      el("div", { class: "mail-actions" }, ...actions, el("a", { class: "mail-work-open-object", href: objectHref(r.id) }, text(t, "mail-ui-open-object", "Open as object"))),
      this.message,
      body, atts, forwarded, sources);
  }
}
