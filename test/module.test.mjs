// Checks of the declaration of pages (i3cm/module.ts), of the template file (i3cm/ui/mail.html)
// and of the texts (i3cm/i18n/*.ftl), read as text without the kernel.
// Run with: node --test test/module.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const read = (p) => readFileSync(path.join(root, p), "utf8");
const moduleTs = read("i3cm/module.ts");
const html = read("i3cm/ui/mail.html");
const ftl = { en: read("i3cm/i18n/en.ftl"), de: read("i3cm/i18n/de.ftl") };
const keys = (text) => new Set([...text.matchAll(/^([A-Za-z][\w-]*)\s*=/gm)].map((m) => m[1]));

/** The pages of module.ts: name, level, titleKey, the text of requires and the icon (if any). */
function pages() {
  const m = /^export const pages: PageDef\[\] = \[[\s\S]*?\n\];/m.exec(moduleTs);
  assert.ok(m, "module.ts declares pages");
  return [...m[0].matchAll(/\{ name: "([^"]+)", level: "([^"]+)", title: "([^"]+)", titleKey: "([^"]+)",\s*requires: (\{[^\n]*?\})(?:, icon: "([^"]+)")? \},?\n/g)]
    .map(([, name, level, , titleKey, requires, icon]) => ({ name, level, titleKey, requires, ...(icon ? { icon } : {}) }));
}

const ADMIN = '{ may: { art: "write", type: "mail:Mailbox", room: "mail" } }';

test("the pages with level, titleKey and requires", () => {
  assert.deepEqual(pages(), [
    { name: "main", level: "work", titleKey: "mail-page-main", requires: '{ profiles: ["reader", "seatReader", "mailboxUser"] }', icon: "mail.svg" },
    { name: "mailboxes", level: "moduleadmin", titleKey: "mail-page-mailboxes", requires: ADMIN },
    { name: "stock", level: "moduleadmin", titleKey: "mail-page-stock", requires: ADMIN },
    { name: "letterheads", level: "moduleadmin", titleKey: "mail-page-letterheads", requires: ADMIN },
    { name: "my-mailbox", level: "self", titleKey: "mail-page-my-mailbox", requires: '{ may: { art: "create", type: "mail:OwnMailbox", room: "mail" } }' },
  ]);
  assert.match(moduleTs, /import type \{[^}]*PageDef[^}]*\} from "@i3cm\/lib";/);
  // the work page's icon is a plain SVG in ui/icons/, drawn in the colour of the text
  const icon = read("i3cm/ui/icons/mail.svg");
  assert.match(icon, /^<svg xmlns="http:\/\/www\.w3\.org\/2000\/svg"/);
  assert.doesNotMatch(icon, /<(script|style|image|foreignObject|a)\b|\bstyle=|\bon\w+=|href=/);
  assert.doesNotMatch(icon.replace(/currentColor|none/g, ""), /(stroke|fill)="[^"]+"/);
});

test("every page has its template with its element, and every template a page", () => {
  const tags = { main: "mail-work", mailboxes: "mail-mailboxes", stock: "mail-stock", letterheads: "mail-letterheads", "my-mailbox": "mail-my-mailbox" };
  for (const p of pages()) {
    const re = new RegExp(`<template data-page="mail" data-name="${p.name}">[\\s\\S]*?<${tags[p.name]}></${tags[p.name]}>[\\s\\S]*?</template>`);
    assert.match(html, re, p.name);
  }
  // the style stands once, in the code of the pages (common.ts), not in each template
  assert.doesNotMatch(html, /<style/);
  const named = [...html.matchAll(/data-page="mail" data-name="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(named.sort(), pages().map((p) => p.name).sort());
});

test("the texts of the pages are there in English and German", () => {
  const en = keys(ftl.en), de = keys(ftl.de);
  const ui = [...en].filter((k) => /^mail-(ui|form|page)-/.test(k));
  assert.ok(ui.length > 50);
  for (const k of ui) assert.ok(de.has(k), `de.ftl lacks ${k}`);
  for (const k of [...de].filter((k) => /^mail-(ui|form|page)-/.test(k))) assert.ok(en.has(k), `en.ftl lacks ${k}`);
  // every key the browser code names
  const dir = path.join(root, "i3cm/ui");
  for (const f of readdirSync(dir).filter((f) => f.endsWith(".ts"))) {
    const code = readFileSync(path.join(dir, f), "utf8");
    for (const [, k] of code.matchAll(/"(mail-(?:ui|form|page)-[A-Za-z0-9-]+)"/g)) {
      if (k === "mail-form-buttons") continue; // a class name
      assert.ok(en.has(k), `${f}: en.ftl lacks ${k}`);
    }
    for (const op of ["prepareStock", "upgradeStock", "freezeStock"]) {
      if (f === "stock.ts") for (const k of [`mail-ui-run-${op}`, `mail-ui-run-${op}-hint`]) assert.ok(en.has(k), k);
    }
  }
  // the titles of the pages
  for (const p of pages()) assert.ok(en.has(p.titleKey) && de.has(p.titleKey), p.titleKey);
});

test("the module and its crates carry one version; the kernel stays 0.13.0-beta.7", () => {
  const version = /name: "mail", [^\n]*version: "([^"]+)"/.exec(moduleTs)[1];
  const cargo = read("ops/Cargo.toml");
  assert.ok(cargo.includes(`version = "${version}"`), `ops/Cargo.toml names ${version}`);
  assert.match(moduleTs, /minKernel: "0\.13\.0-beta\.7"/);
});
