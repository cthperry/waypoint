import { test } from "node:test";
import assert from "node:assert/strict";
import type { FileEntry } from "../api.ts";
import { nextSort, sortEntries } from "./sort.ts";
import { expandListing } from "./listing.ts";

const file = (name: string, size: number | null, modified: number | null, isDir = false): FileEntry => ({
  name,
  path: `C:\\x\\${name}`,
  isDir,
  isLink: false,
  hidden: false,
  size: isDir ? null : size,
  modified,
});

// 已依 Rust 的規則排好：資料夾在前、名稱自然排序。
const sample = [
  file("Beta", null, 50, true),
  file("alpha", null, 10, true),
  file("a2.txt", 300, 30),
  file("a10.txt", 100, 30),
  file("b.jpg", 200, 20),
  file("c", 50, null),
  file("d.TXT", 300, 40),
];
const names = (list: FileEntry[]) => list.map((e) => e.name);

test("名稱遞增維持 Rust 的順序，遞減只反轉同類型內的順序", () => {
  assert.equal(sortEntries(sample, { column: "name", descending: false }), sample);
  assert.deepEqual(names(sortEntries(sample, { column: "name", descending: true })), ["alpha", "Beta", "d.TXT", "c", "b.jpg", "a10.txt", "a2.txt"]);
});

test("大小、日期、類型：資料夾一律在前，同值依名稱", () => {
  assert.deepEqual(names(sortEntries(sample, { column: "size", descending: false })), ["Beta", "alpha", "c", "a10.txt", "b.jpg", "a2.txt", "d.TXT"]);
  assert.deepEqual(names(sortEntries(sample, { column: "size", descending: true })), ["alpha", "Beta", "d.TXT", "a2.txt", "b.jpg", "a10.txt", "c"]);
  assert.deepEqual(names(sortEntries(sample, { column: "modified", descending: false })), ["alpha", "Beta", "c", "b.jpg", "a2.txt", "a10.txt", "d.TXT"]);
  assert.deepEqual(names(sortEntries(sample, { column: "modified", descending: true })), ["Beta", "alpha", "d.TXT", "a10.txt", "a2.txt", "b.jpg", "c"]);
  // 沒有副檔名排最前；副檔名不分大小寫
  assert.deepEqual(names(sortEntries(sample, { column: "type", descending: false })), ["Beta", "alpha", "c", "b.jpg", "a2.txt", "a10.txt", "d.TXT"]);
});

test("點欄位標題切換方向", () => {
  assert.deepEqual(nextSort({ column: "name", descending: false }, "name"), { column: "name", descending: true });
  assert.deepEqual(nextSort({ column: "name", descending: true }, "size"), { column: "size", descending: true });
  assert.deepEqual(nextSort({ column: "size", descending: true }, "type"), { column: "type", descending: false });
});

test("十萬個項目排序夠快（量測）", () => {
  const n = 100_000;
  const big: FileEntry[] = [];
  let seed = 7;
  const rand = () => (seed = (seed * 1103515245 + 12345) % 2 ** 31) / 2 ** 31;
  const exts = ["txt", "jpg", "pdf", "docx", "zip", ""];
  for (let i = 0; i < n; i++) {
    const ext = exts[i % exts.length];
    big.push(file(`file${String(i).padStart(6, "0")}${ext ? "." + ext : ""}`, Math.floor(rand() * 1e9), Math.floor(1.7e12 + rand() * 1e10), i < 500));
  }
  const times: string[] = [];
  for (const spec of [
    { column: "name", descending: true },
    { column: "size", descending: false },
    { column: "modified", descending: true },
    { column: "type", descending: false },
  ] as const) {
    const started = performance.now();
    const sorted = sortEntries(big, spec);
    const ms = performance.now() - started;
    times.push(`${spec.column}${spec.descending ? "↓" : "↑"} ${ms.toFixed(0)} ms`);
    assert.equal(sorted.length, n);
    assert.ok(sorted.slice(0, 500).every((e) => e.isDir));
    assert.ok(ms < 1000, `${spec.column} 排序花了 ${ms} ms`);
  }
  console.log(`  十萬個項目排序：${times.join("、")}`);
});

test("精簡格式還原成逐列項目", () => {
  const listing = expandListing({
    path: "C:\\x",
    parent: "C:\\",
    crumbs: [],
    sep: "\\",
    names: ["sub", "a.txt"],
    flags: [1, 2 | 4],
    sizes: [null, 5],
    modified: [1, null],
  });
  assert.deepEqual(listing.entries, [
    { name: "sub", path: "C:\\x\\sub", isDir: true, isLink: false, hidden: false, size: null, modified: 1 },
    { name: "a.txt", path: "C:\\x\\a.txt", isDir: false, isLink: true, hidden: true, size: 5, modified: null },
  ]);
  const root = expandListing({ path: "C:\\", parent: null, crumbs: [], sep: "\\", names: ["a"], flags: [0], sizes: [1], modified: [1] });
  assert.equal(root.entries[0].path, "C:\\a");
  const odd = expandListing({ path: "C:\\x", parent: null, crumbs: [], sep: "\\", names: ["a"], flags: [0], sizes: [1], modified: [1], paths: ["D:\\elsewhere\\a"] });
  assert.equal(odd.entries[0].path, "D:\\elsewhere\\a");
});
