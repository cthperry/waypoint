import { test } from "node:test";
import assert from "node:assert/strict";
import {
  canUseFastIndex,
  clampCursor,
  describeResult,
  describeStatus,
  formatCount,
  type SearchResponse,
  type SearchStatus,
} from "./search.ts";

const idle: SearchStatus = { building: false, current: null, scanned: 0, pending: [], roots: [], total: 0 };

test("formatCount adds thousands separators", () => {
  assert.equal(formatCount(4123456), "4,123,456");
  assert.equal(formatCount(12), "12");
});

test("describeStatus covers building, empty and ready", () => {
  assert.equal(describeStatus(null), "讀取索引狀態中…");
  assert.equal(describeStatus(idle), "尚未建立索引");
  assert.equal(
    describeStatus({ ...idle, building: true, current: "C:\\", scanned: 1500, pending: ["D:\\"], total: 0 }),
    "建立索引中：C:\\（已掃描 1,500 筆，還有 1 個位置排隊）",
  );
  const ready: SearchStatus = {
    ...idle,
    total: 2000000,
    roots: [
      { path: "C:\\", entries: 1500000, method: "mft", millis: 8200, memoryMb: 120 },
      { path: "D:\\", entries: 500000, method: "walk", millis: 12000, memoryMb: 40 },
    ],
  };
  assert.equal(describeStatus(ready), "已索引 2,000,000 筆（C:\\、D:\\，12.0 秒）");
  assert.equal(canUseFastIndex(ready), true);
  assert.equal(canUseFastIndex({ ...ready, roots: [ready.roots[0]] }), false);
  assert.equal(canUseFastIndex({ ...ready, roots: [{ ...ready.roots[1], path: "/home/perry" }] }), false);
});

test("describeResult", () => {
  const base: SearchResponse = {
    total: 0,
    hits: [],
    millis: 3.4,
    indexed: 10,
    building: false,
    scopeIndexed: true,
    incomplete: false,
    error: null,
  };
  assert.equal(describeResult(base, 0), "沒有符合的項目");
  assert.equal(describeResult({ ...base, building: true }, 0), "目前還沒找到（索引仍在建立中）");
  assert.equal(describeResult({ ...base, total: 1200 }, 500), "找到 1,200 筆，顯示前 500 筆・3 ms");
  assert.equal(describeResult({ ...base, total: 2 }, 2), "找到 2 筆・3 ms");
  assert.equal(describeResult({ ...base, error: "看不懂" }, 0), "看不懂");
  assert.match(describeResult({ ...base, total: 2, incomplete: true }, 2), /還沒讀取/);
});

test("clampCursor", () => {
  assert.equal(clampCursor(-3, 10), 0);
  assert.equal(clampCursor(15, 10), 9);
  assert.equal(clampCursor(4, 0), 0);
});
