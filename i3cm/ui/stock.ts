// <mail-stock>: the administration page of the stock runs. `prepareStock`, `upgradeStock` and
// `freezeStock` (the last with a dry run) are called as they are; the page only goes on with the
// cursors each answer names, until none is left, and adds the answers up. No logic of its own:
// whether a call made progress is read from the answer (`done`, `frozen`, `archiveOrders`,
// `madeRoom`), and `busy: true` means "call again later".
import { I3cmElement, el } from "@i3cm/ui";
import { errorView, operation, text, type T } from "./common.ts";
import type { FieldDef } from "./operation-form.ts";

/** One stock run: its operation, the fields of its first call and its dry-run parameter. */
export interface StockRun { op: "prepareStock" | "upgradeStock" | "freezeStock"; schema: FieldDef[]; dryRun?: string }

export const RUNS: StockRun[] = [
  { op: "prepareStock", schema: [{ name: "limit", labelKey: "mail-ui-field-limit", label: "Items per call", kind: "number", hint: "1 to 200; 50 when empty", hintKey: "mail-ui-hint-limit-200" }] },
  { op: "upgradeStock", schema: [{ name: "limit", labelKey: "mail-ui-field-limit", label: "Items per call", kind: "number", hint: "1 to 100; 50 when empty", hintKey: "mail-ui-hint-limit-100" }] },
  { op: "freezeStock", dryRun: "dryRun", schema: [{ name: "limit", labelKey: "mail-ui-field-limit", label: "Items per call", kind: "number", hint: "1 to 100; 50 when empty", hintKey: "mail-ui-hint-limit-100" }] },
];

type Answer = Record<string, unknown>;

const cursor = (v: unknown): string | null => (typeof v === "string" && v !== "" ? v : null);

/**
 * `limit` as the form gives it: a number, or the text typed (the frame's form gives raw text);
 * left out (undefined) when it is empty or no number.
 */
export function limitOf(v: unknown): number | undefined {
  if (typeof v === "number") return Number.isFinite(v) ? v : undefined;
  if (typeof v !== "string") return undefined;
  const s = v.trim();
  if (!/^[+-]?(?:\d+(?:[.,]\d*)?|[.,]\d+)$/.test(s)) return undefined;
  return Number(s.replace(",", "."));
}

/** The parameters of the first call from the values of the form: `limit` as a number (or left
 *  out) and, for a run with a dry run, its parameter. */
export function firstParams(run: StockRun, values: Record<string, unknown> | null | undefined, dry: boolean): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  const limit = limitOf(values?.limit);
  if (limit !== undefined) out.limit = limit;
  if (run.dryRun) out[run.dryRun] = dry;
  return out;
}

/** Whether an answer says work was done: a positive `done`, `frozen` or `archiveOrders` at any
 *  depth, or `madeRoom` (the room of letterheads was made; the next call goes on at the same
 *  cursor). */
export function madeProgress(answer: unknown): boolean {
  const walk = (v: unknown): boolean => {
    if (!v || typeof v !== "object" || Array.isArray(v)) return false;
    for (const [k, x] of Object.entries(v as Answer)) {
      if (k === "madeRoom" && x != null && x !== false) return true;
      if (["done", "frozen", "archiveOrders"].includes(k) && typeof x === "number" && x > 0) return true;
      if (walk(x)) return true;
    }
    return false;
  };
  return walk(answer);
}

/**
 * The parameters of the next call after an answer, or null when the run is through: `after` from
 * `next`; for `upgradeStock` also `inboxAfter` from `inbox.next` and `flagsAfter` from
 * `flags.next`. `limit` and a dry run stay as in the first call.
 */
export function nextParams(op: StockRun["op"], answer: Answer, first: Record<string, unknown>): Record<string, unknown> | null {
  const keep: Record<string, unknown> = {};
  if (first.limit !== undefined) keep.limit = first.limit;
  if (op === "freezeStock" && first.dryRun !== undefined) keep.dryRun = first.dryRun === true;
  const after = cursor(answer.next);
  if (op !== "upgradeStock") return after ? { ...keep, after } : null;
  const inbox = cursor((answer.inbox as Answer | undefined)?.next);
  const flags = cursor((answer.flags as Answer | undefined)?.next);
  if (!after && !inbox && !flags) return null;
  return { ...keep, ...(after ? { after } : {}), ...(inbox ? { inboxAfter: inbox } : {}), ...(flags ? { flagsAfter: flags } : {}) };
}

/** The totals of a run: every number of the answers added up by its path (`inbox.done`). */
export interface Totals { calls: number; sums: Record<string, number>; firstFailure: unknown }

export function emptyTotals(): Totals {
  return { calls: 0, sums: {}, firstFailure: null };
}

/** Add one answer: numbers by path (`busy` is no count), and the first `firstFailure` that is not null. */
export function addAnswer(tot: Totals, answer: unknown): Totals {
  tot.calls += 1;
  const walk = (v: unknown, path: string): void => {
    if (typeof v === "number" && Number.isFinite(v)) { tot.sums[path] = (tot.sums[path] ?? 0) + v; return; }
    if (!v || typeof v !== "object" || Array.isArray(v)) return;
    for (const [k, x] of Object.entries(v as Answer)) {
      const p = path ? `${path}.${k}` : k;
      if (k === "firstFailure") { if (tot.firstFailure == null && x != null) tot.firstFailure = x; continue; }
      walk(x, p);
    }
  };
  walk(answer, "");
  return tot;
}

/** The keys shown first, in this order; every other number follows. */
export const MAIN_KEYS = ["done", "skipped", "protected", "refused", "failed", "passed"];

const mainOf = (k: string): number => {
  const last = k.split(".").pop() ?? k;
  const i = MAIN_KEYS.indexOf(last);
  return i < 0 ? MAIN_KEYS.length : i;
};

/** The sums in the order shown: main keys first (by key, then path), then the rest by path. */
export function sumRows(tot: Totals): Array<[string, number]> {
  return Object.entries(tot.sums).sort(([a], [b]) => mainOf(a) - mainOf(b) || a.localeCompare(b));
}

/** The state of one run on the page. */
export interface RunState {
  first: Record<string, unknown> | null;
  next: Record<string, unknown> | null;
  answers: unknown[];
  totals: Totals;
  /** A dry run: nothing is written, the counts say what a run would do. */
  dry: boolean;
  running: boolean;
  stop: boolean;
  error: unknown;
  /** Why the automatic run waits (the server is busy, or no progress): `next` stays for "Continue". */
  note: string | null;
  /** The parameters of the calls since the last one that made progress (JSON). */
  seen: Set<string>;
}

const fresh = (dry = false): RunState => ({ first: null, next: null, answers: [], totals: emptyTotals(), dry, running: false, stop: false, error: null, note: null, seen: new Set() });

type Form = HTMLElement & { schema?: unknown; values?: Record<string, unknown> };

export class StockElement extends I3cmElement {
  state: Record<string, RunState> = {};
  /** Go on by itself after each answer until the run is through or stopped. */
  auto: Record<string, boolean> = {};
  /** The pause between two automatic calls, in milliseconds. */
  pause = 500;
  private forms: Record<string, Form> = {};
  private boxes: Record<string, HTMLElement> = {};
  private started = false;

  override update(): void {
    if (!this.api) return;
    if (!this.started) {
      this.started = true;
      this.build();
    }
  }

  private build(): void {
    const t = this.t as T;
    const sections = RUNS.map((run) => {
      this.state[run.op] = fresh();
      const f = el("mail-operation-form", { operation: `mail:${run.op}`, "submit-label-key": "mail-ui-start", "submit-label": "Start", keep: true,
        ...(run.dryRun ? { "dry-run-param": run.dryRun } : {}) }) as Form;
      f.schema = run.schema;
      f.addEventListener("done", (ev: Event) => this.begin(run, (ev as CustomEvent).detail?.result, f, false));
      f.addEventListener("dry-run", (ev: Event) => this.begin(run, (ev as CustomEvent).detail?.result, f, true));
      Object.assign(f, { api: this.api, mt: this.t });
      this.forms[run.op] = f;
      const box = el("div", { class: "mail-run-state" });
      this.boxes[run.op] = box;
      return el("section", { class: "mail-run", "data-op": run.op },
        el("h3", {}, text(t, `mail-ui-run-${run.op}`, run.op)),
        el("p", { class: "mail-hint" }, text(t, `mail-ui-run-${run.op}-hint`, "")),
        f, box);
    });
    this.replaceChildren(el("h2", {}, text(t, "mail-page-stock", "Stock")),
      el("p", { class: "mail-hint" }, text(t, "mail-ui-stock-hint", "Each run is called again with the cursor of its answer until none is left.")),
      ...sections);
    for (const run of RUNS) this.draw(run.op);
  }

  /** The first call of a run answered (through the form): a new run begins with it; a run of the
   *  same operation still under way is stopped. */
  private begin(run: StockRun, answer: unknown, f: Form, dry: boolean): void {
    const old = this.state[run.op];
    if (old) old.stop = true;
    const s = fresh(dry);
    s.first = firstParams(run, f.values, dry);
    this.state[run.op] = s;
    this.record(run, s, answer, s.first);
    if (this.auto[run.op] && s.next && !s.note) void this.go(run.op);
  }

  /** One answer into its run: totals, the next call, and whether the automatic run waits. */
  private record(run: StockRun, s: RunState, answer: unknown, sent: Record<string, unknown>): void {
    const a = (answer ?? {}) as Answer;
    s.answers.push(answer);
    addAnswer(s.totals, answer);
    const busy = a.busy === true;
    let next = nextParams(run.op, a, s.first ?? {});
    // busy: not through; without a cursor of its own the same call is made again later
    if (busy && !next) next = { ...sent };
    // the calls since the last progress: a cursor among them named again is no progress
    if (madeProgress(a)) s.seen.clear();
    else s.seen.add(JSON.stringify(sent));
    s.note = busy ? text(this.t, "mail-ui-busy", "The server is busy: continue later.")
      // a cursor named again without any work in between: the automatic run waits, Continue stays
      : next && s.seen.has(JSON.stringify(next)) ? text(this.t, "mail-ui-no-progress", "The answer named a cursor again without progress; the run waits: continue by hand.")
        : null;
    s.next = next;
    if (this.state[run.op] === s) this.draw(run.op);
  }

  /** Go on with the run: one call, or (auto) calls until it is through, stopped, refused or waits. */
  async go(op: string): Promise<void> {
    const run = RUNS.find((r) => r.op === op);
    const s = this.state[op];
    if (!run || !s || s.running || !s.next) return;
    s.running = true;
    s.stop = false;
    s.error = null;
    s.note = null;
    this.draw(op);
    const mine = () => this.state[op] === s && !s.stop;
    do {
      const sent = s.next;
      if (!sent) break;
      try {
        const answer = await operation(this.api, op, sent);
        if (this.state[op] !== s) break;
        this.record(run, s, answer, sent);
      } catch (e) {
        s.error = e;
        break;
      }
      if (!(this.auto[op] && mine() && s.next && !s.note)) break;
      if (this.pause > 0) await new Promise((r) => setTimeout(r, this.pause));
    } while (this.auto[op] && mine() && s.next && !s.note);
    s.running = false;
    this.changed();
    if (this.state[op] === s) this.draw(op);
  }

  /** Leaving the page stops every automatic run after the call under way. */
  disconnectedCallback(): void {
    for (const s of Object.values(this.state)) s.stop = true;
  }

  /** Stop an automatic run after the call under way. */
  stop(op: string): void {
    const s = this.state[op];
    if (s) { s.stop = true; this.draw(op); }
  }

  draw(op: string): void {
    const box = this.boxes[op], s = this.state[op];
    if (!box || !s) return;
    const t = this.t as T;
    const auto = el("label", { class: "mail-auto" },
      el("input", { type: "checkbox", class: "mail-auto-box", checked: !!this.auto[op], onchange: (ev: Event) => { this.auto[op] = !!(ev.target as HTMLInputElement | null)?.checked; } }),
      " ", text(t, "mail-ui-auto", "Go on by itself"));
    const buttons = el("div", { class: "mail-run-buttons" },
      auto,
      el("button", { type: "button", class: "mail-continue", disabled: !s.next || s.running, onclick: () => void this.go(op) }, text(t, "mail-ui-continue", "Continue")),
      s.running ? el("button", { type: "button", class: "mail-stop", disabled: s.stop, onclick: () => this.stop(op) }, text(t, "mail-ui-stop", "Stop")) : null);
    const status = !s.answers.length ? null
      : el("p", { class: "mail-status", role: "status" },
        s.dry ? `${text(t, "mail-ui-dry-run", "Dry run: nothing was written.")} ` : "",
        s.running ? text(t, "mail-ui-running", "Running… {n} calls so far.", { n: s.totals.calls })
          : s.next ? text(t, "mail-ui-more", "{n} calls; not through yet: continue.", { n: s.totals.calls })
            : text(t, "mail-ui-through", "{n} calls; the run is through.", { n: s.totals.calls }));
    const rows = sumRows(s.totals);
    // upgradeStock begins its queue again in a call without `after`: a mail passed over counts in each such call
    const perCall = op === "upgradeStock" && rows.some(([k]) => /(^|\.)(passed|protected)$/.test(k))
      ? el("p", { class: "mail-hint" }, text(t, "mail-ui-per-call", "“passed” and “protected” are counted per call: a mail passed over again counts again."))
      : null;
    const sums = rows.length
      ? el("table", { class: "mail-sums" },
        el("caption", {}, s.dry ? text(t, "mail-ui-sums-dry", "Totals of the dry run (nothing written)") : text(t, "mail-ui-sums", "Totals")),
        el("tbody", {}, rows.map(([k, v]) => el("tr", {}, el("th", { scope: "row" }, k), el("td", {}, String(v))))))
      : null;
    const failure = s.totals.firstFailure != null
      ? el("div", { class: "mail-first-failure" }, el("h4", {}, text(t, "mail-ui-first-failure", "First failure")), el("pre", {}, JSON.stringify(s.totals.firstFailure, null, 2)))
      : null;
    const answers = s.answers.length
      ? el("details", { class: "mail-answers" }, el("summary", {}, text(t, "mail-ui-answers", "Answers of each call ({n})", { n: s.answers.length })),
        el("ol", {}, s.answers.map((a) => el("li", {}, el("pre", {}, JSON.stringify(a, null, 2))))))
      : null;
    box.replaceChildren(buttons, status ?? "", s.note ? el("p", { class: "mail-status" }, s.note) : "",
      s.error ? errorView(s.error, this.api) : "", sums ?? "", perCall ?? "", failure ?? "", answers ?? "");
  }
}
