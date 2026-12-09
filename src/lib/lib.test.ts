import { test } from "node:test";
import assert from "node:assert/strict";
import { formatSize, formatDate, typeLabel } from "./format.ts";
import { filterByName } from "./filter.ts";
import { createNav, visit, goBack, goForward, samePath } from "./navigator.ts";

test("formatSize uses 1024 units and one decimal", () => {
  assert.equal(formatSize(0), "0 B");
  assert.equal(formatSize(1023), "1023 B");
  assert.equal(formatSize(1024), "1 KB");
  assert.equal(formatSize(1536), "1.5 KB");
  assert.equal(formatSize(5 * 1024 ** 3), "5 GB");
  assert.equal(formatSize(null), "");
});

test("formatDate pads fields", () => {
  assert.equal(formatDate(new Date(2026, 0, 2, 3, 4).getTime()), "2026/01/02 03:04");
});

test("typeLabel", () => {
  assert.equal(typeLabel("a.pdf", false), "PDF 檔案");
  assert.equal(typeLabel(".gitignore", false), "檔案");
  assert.equal(typeLabel("docs", true), "資料夾");
});

test("filter: contains, wildcard, case-insensitive", () => {
  const items = ["Report.pdf", "report-2.docx", "photo.jpg"].map((name) => ({ name }));
  assert.deepEqual(filterByName(items, "REPORT").map((i) => i.name), ["Report.pdf", "report-2.docx"]);
  assert.deepEqual(filterByName(items, "*.pdf").map((i) => i.name), ["Report.pdf"]);
  assert.deepEqual(filterByName(items, "photo.???").map((i) => i.name), ["photo.jpg"]);
  assert.deepEqual(filterByName(items, "(").length, 0);
  assert.equal(filterByName(items, "  ").length, 3);
});

test("navigator: back, forward, and new visits clear forward", () => {
  let nav = createNav("C:\\a");
  nav = visit(nav, "C:\\b");
  nav = visit(nav, "C:\\c");
  nav = goBack(nav)!;
  assert.equal(nav.path, "C:\\b");
  nav = goForward(nav)!;
  assert.equal(nav.path, "C:\\c");
  nav = goBack(nav)!;
  nav = visit(nav, "C:\\d");
  assert.equal(goForward(nav), null);
  assert.deepEqual(nav.back, ["C:\\a", "C:\\b"]);
});

test("navigator: same path in different case is not a new visit", () => {
  const nav = visit(createNav("C:\\Users"), "c:\\users\\");
  assert.equal(nav.back.length, 0);
  assert.ok(samePath("C:\\X", "c:\\x\\"));
});
