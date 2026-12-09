import { test } from "node:test";
import assert from "node:assert/strict";
import {
  buildMarks,
  countsText,
  foldersWithDifferences,
  hiddenWhenDiffOnly,
  joinRelative,
  markKey,
  pathsToSelect,
  progressText,
  type CompareCounts,
  type CompareReport,
} from "./compare.ts";
import { lastSegment, mirrorNavigation, splitPath } from "./syncNav.ts";
import { loadFlag, saveFlag } from "./prefs.ts";

const zero: CompareCounts = { leftOnly: 0, rightOnly: 0, same: 0, different: 0 };

const report: CompareReport = {
  left: "C:\\L",
  right: "D:\\R",
  options: { recursive: true, content: false },
  items: [
    { name: "docs", isDir: true, status: "different", left: "C:\\L\\docs", right: "D:\\R\\Docs", counts: { ...zero, leftOnly: 2, same: 1 } },
    { name: "keep", isDir: true, status: "same", left: "C:\\L\\keep", right: "D:\\R\\keep", counts: { ...zero, same: 3 } },
    { name: "a.txt", isDir: false, status: "same", left: "C:\\L\\a.txt", right: "D:\\R\\a.txt", counts: null },
    { name: "b.txt", isDir: false, status: "different", left: "C:\\L\\b.txt", right: "D:\\R\\b.txt", counts: null },
    { name: "only-l.txt", isDir: false, status: "leftOnly", left: "C:\\L\\only-l.txt", right: null, counts: null },
    { name: "only-r.txt", isDir: false, status: "rightOnly", left: null, right: "D:\\R\\only-r.txt", counts: null },
  ],
  counts: { leftOnly: 1, rightOnly: 1, same: 2, different: 2 },
  total: { leftOnly: 3, rightOnly: 1, same: 6, different: 2 },
  folders: [
    { relative: "docs", counts: { ...zero, leftOnly: 2, same: 1 } },
    { relative: "keep", counts: { ...zero, same: 3 } },
  ],
  errors: [],
};

test("compare: marks are keyed per side, case-insensitively", () => {
  const left = buildMarks(report, "left");
  const right = buildMarks(report, "right");
  assert.equal(left.size, 5);
  assert.equal(right.size, 5);
  assert.equal(left.get(markKey("c:\\l\\ONLY-L.txt"))?.status, "leftOnly");
  assert.equal(right.get(markKey("D:\\R\\docs\\"))?.status, "different");
  assert.equal(left.get(markKey("C:\\L\\docs"))?.title, "不同（資料夾內：只在左側 2、相同 1）");
  assert.equal(left.get(markKey("C:\\L\\keep"))?.title, "相同");
  assert.equal(right.has(markKey("C:\\L\\only-l.txt")), false);
});

test("compare: a folder compared only by name says so", () => {
  const flat: CompareReport = {
    ...report,
    items: [{ name: "x", isDir: true, status: "same", left: "C:\\L\\x", right: "D:\\R\\x", counts: null }],
  };
  assert.match(buildMarks(flat, "left").get(markKey("C:\\L\\x"))!.title, /未比對/);
});

test("compare: selection takes one-sided and different items", () => {
  assert.deepEqual(pathsToSelect(report, "left"), ["C:\\L\\docs", "C:\\L\\b.txt", "C:\\L\\only-l.txt"]);
  assert.deepEqual(pathsToSelect(report, "right"), ["D:\\R\\Docs", "D:\\R\\b.txt", "D:\\R\\only-r.txt"]);
});

test("compare: diff-only hides only rows known to be the same", () => {
  assert.equal(hiddenWhenDiffOnly({ status: "same", title: "" }), true);
  assert.equal(hiddenWhenDiffOnly({ status: "different", title: "" }), false);
  assert.equal(hiddenWhenDiffOnly(undefined), false);
});

test("compare: counts text skips zeroes", () => {
  assert.equal(countsText(report.counts), "只在左側 1・只在右側 1・不同 2・相同 2");
  assert.equal(countsText({ ...zero, same: 4 }), "相同 4");
  assert.equal(countsText(zero), "沒有項目");
});

test("compare: folders with differences and progress text", () => {
  assert.deepEqual(foldersWithDifferences(report).map((f) => f.relative), ["docs"]);
  assert.equal(progressText({ phase: "hash", done: 50, total: 200, current: "a.bin" }), "比對內容 25%（a.bin）");
  assert.equal(progressText({ phase: "scan", done: 3, total: 0, current: null }), "掃描中…已讀 3 個資料夾");
  assert.equal(progressText(null), "比對中…");
});

test("syncNav: split paths into root and parts", () => {
  assert.deepEqual(splitPath("C:\\Users\\me\\"), { root: "C:\\", parts: ["Users", "me"] });
  assert.deepEqual(splitPath("C:"), { root: "C:/", parts: [] });
  assert.deepEqual(splitPath("\\\\nas\\share\\docs"), { root: "\\\\nas\\share\\", parts: ["docs"] });
  assert.deepEqual(splitPath("/home/me"), { root: "/", parts: ["home", "me"] });
  assert.equal(splitPath("relative\\x"), null);
});

test("syncNav: entering, going up and jumping back mirror onto the other side", () => {
  assert.equal(mirrorNavigation("C:\\a", "C:\\a\\b", "D:\\x"), "D:\\x\\b");
  assert.equal(mirrorNavigation("C:\\a\\b", "C:\\a", "D:\\x\\y"), "D:\\x");
  assert.equal(mirrorNavigation("C:\\A\\b", "c:\\a\\B\\c\\d", "D:\\x\\b"), "D:\\x\\b\\c\\d");
  // 上一頁跳到旁邊的資料夾：往上一層再進入 c
  assert.equal(mirrorNavigation("C:\\a\\b", "C:\\a\\c", "D:\\x\\b"), "D:\\x\\c");
  assert.equal(mirrorNavigation("C:\\a", "C:\\", "D:\\x"), "D:\\");
  assert.equal(mirrorNavigation("/home/a", "/home/a/b", "/srv"), "/srv/b");
});

test("syncNav: unrelated or impossible moves are not mirrored", () => {
  assert.equal(mirrorNavigation("C:\\a", "D:\\a\\b", "E:\\x"), null);
  assert.equal(mirrorNavigation("C:\\a\\b\\c", "C:\\", "D:\\x"), null);
  assert.equal(mirrorNavigation("C:\\a", "relative", "D:\\x"), null);
  assert.equal(lastSegment("C:\\a\\Photos"), "Photos");
  assert.equal(lastSegment("C:\\"), "C:\\");
});

test("compare: relative folders join onto either side", () => {
  assert.equal(joinRelative("C:\\L", "docs\\deep"), "C:\\L\\docs\\deep");
  assert.equal(joinRelative("D:\\", "docs"), "D:\\docs");
  assert.equal(joinRelative("/srv", "a/b"), "/srv/a/b");
});

test("prefs: flags round-trip and fall back when storage fails", () => {
  const data = new Map<string, string>();
  const store = { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v) };
  assert.equal(loadFlag("x", true, store), true);
  saveFlag("x", false, store);
  assert.equal(loadFlag("x", true, store), false);
  const broken = {
    getItem: (): string | null => {
      throw new Error("no");
    },
    setItem: () => {
      throw new Error("no");
    },
  };
  assert.equal(loadFlag("x", true, broken), true);
  saveFlag("x", true, broken);
  assert.equal(loadFlag("x", false, null), false);
});
