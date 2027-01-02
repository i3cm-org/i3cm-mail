// <mail-letterheads>: letterheads are template series of the module `tpl`. This page lists only
// the letterheads of earlier versions (`mail:Letterhead`) with whether `prepareStock` has brought
// each over (`convertedTo`), and leads to `tpl`, where letterheads are kept. It writes nothing.
import { I3cmElement, el, fetchAll, loadBatches, objectHref, pageHref } from "@i3cm/ui";
import { attrsOf, errorView, isId, pageStyle, text, type Obj, type T } from "./common.ts";

export const LETTERHEAD = "mail:Letterhead";

/** A letterhead of an earlier version: its name and the series it was brought over to. */
export interface OldLetterhead { id: string; name: string; convertedTo: string | null }

export class LetterheadsElement extends I3cmElement {
  rows: OldLetterhead[] = [];
  truncated = false;
  loaded = false;
  error: unknown = null;
  private started = false;

  override update(): void {
    if (!this.api) return;
    if (!this.started) {
      this.started = true;
      void this.load();
    }
  }

  async load(): Promise<void> {
    try {
      const { items, truncated } = await fetchAll<{ id?: unknown }>(this.api, `/v1/types/${encodeURIComponent(LETTERHEAD)}/objects`, { pageSize: 200, maxPages: 5 });
      const ids = items.map((x) => x?.id).filter(isId);
      const objects = ids.length ? await loadBatches<Obj>(this.api, ids) : [];
      this.rows = objects.map((o) => {
        const a = attrsOf(o, LETTERHEAD);
        return { id: String(o.id), name: typeof a.name === "string" ? a.name : "", convertedTo: isId(a.convertedTo) ? a.convertedTo : null };
      });
      this.truncated = truncated;
      this.error = null;
    } catch (e) {
      this.error = e;
    }
    this.loaded = true;
    this.draw();
  }

  draw(): void {
    const t = this.t as T;
    const intro = [
      pageStyle(),
      el("h2", {}, text(t, "mail-page-letterheads", "Letterheads")),
      el("p", {}, text(t, "mail-ui-letterheads-intro", "Letterheads are template series of the module tpl (kind letterhead). They are written, published and retired there.")),
      el("p", {}, el("a", { href: pageHref("tpl", "main"), class: "mail-link-tpl" }, text(t, "mail-ui-letterheads-to-tpl", "Maintain letterheads in tpl"))),
      el("h3", {}, text(t, "mail-ui-letterheads-old", "Letterheads of earlier versions")),
      el("p", { class: "mail-hint" }, text(t, "mail-ui-letterheads-old-hint", "prepareStock brings each of them over to a series of tpl; until then drafts keep using them.")),
    ];
    if (!this.loaded) {
      this.replaceChildren(...intro, el("p", { class: "mail-status", "aria-busy": "true" }, text(t, "mail-ui-loading", "Loading…")));
      return;
    }
    if (this.error) {
      this.replaceChildren(...intro, errorView(this.error, this.api),
        el("button", { type: "button", class: "mail-retry", onclick: () => void this.load() }, text(t, "mail-ui-retry", "Try again")));
      return;
    }
    if (!this.rows.length) {
      this.replaceChildren(...intro, el("p", { class: "mail-status" }, text(t, "mail-ui-letterheads-none", "No letterheads of earlier versions that you read.")));
      return;
    }
    const open = this.rows.filter((r) => !r.convertedTo).length;
    this.replaceChildren(...intro,
      el("p", { class: "mail-status" }, text(t, "mail-ui-letterheads-count", "{n} letterheads that you read, {open} not brought over yet.", { n: this.rows.length, open })),
      el("table", { class: "mail-rows" },
        el("thead", {}, el("tr", {},
          el("th", { scope: "col" }, text(t, "mail-ui-field-name", "Name")),
          el("th", { scope: "col" }, text(t, "mail-ui-letterheads-converted", "Brought over to tpl")))),
        el("tbody", {}, this.rows.map((r) => el("tr", {},
          el("th", { scope: "row" }, el("a", { href: objectHref(r.id) }, r.name || text(t, "mail-ui-unnamed", "(no name)"))),
          el("td", {}, r.convertedTo
            ? el("a", { href: objectHref(r.convertedTo) }, text(t, "mail-ui-letterheads-series", "yes, open the series"))
            : text(t, "mail-ui-no", "no")))))),
      this.truncated ? el("p", { class: "mail-hint" }, text(t, "mail-ui-truncated", "Only the first entries are shown.")) : "");
  }
}
