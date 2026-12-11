import { test } from "node:test";
import assert from "node:assert/strict";
import {
  canUseFastIndex,
  clampCursor,
  describeResult,
  describeStatus,
  formatCount,
  type SearchResponse,
  type SearchRootInfo,
  type SearchStatus,
} from "./search.ts";
import { formatDate } from "./format.ts";

const idle: SearchStatus = {
  building: false,
  loading: false,
  current: null,
  scanned: 0,
  pending: [],
  roots: [],
  total: 0,
  changes: 0,
};

const root = (path: string, method: "mft" | "walk", extra: Partial<SearchRootInfo> = {}): SearchRootInfo => ({
  path,
  entries: 1000,
  method,
  millis: 1000,
  memoryMb: 1,
  builtAt: 0,
  loaded: false,
  live: null,
  refreshing: false,
  scanned: 0,
  ...extra,
});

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
      root("C:\\", "mft", { entries: 1500000, millis: 8200, memoryMb: 120 }),
      root("D:\\", "walk", { entries: 500000, millis: 12000, memoryMb: 40 }),
    ],
  };
  assert.equal(describeStatus(ready), "已索引 2,000,000 筆（C:\\、D:\\，12.0 秒）");
  assert.equal(canUseFastIndex(ready), true);
  assert.equal(canUseFastIndex({ ...ready, roots: [ready.roots[0]] }), false);
  assert.equal(canUseFastIndex({ ...ready, roots: [{ ...ready.roots[1], path: "/home/perry" }] }), false);
});

test("describeStatus shows loaded index, background refresh and live updates", () => {
  assert.equal(describeStatus({ ...idle, loading: true, building: true }), "載入索引中…");
  const builtAt = new Date(2026, 11, 10, 14, 32).getTime();
  const loaded: SearchStatus = {
    ...idle,
    loading: true,
    building: true,
    total: 1234,
    roots: [root("C:\\", "mft", { loaded: true, builtAt, live: "journal" })],
  };
  assert.equal(describeStatus(loaded), `已載入索引（建立於 ${formatDate(builtAt)}）・共 1,234 筆（C:\\）・即時更新中`);
  assert.match(describeStatus(loaded), /建立於 2026\/12\/10 14:32/);
  const refreshing: SearchStatus = {
    ...loaded,
    loading: false,
    building: false,
    roots: [root("D:\\", "walk", { loaded: true, builtAt, live: "watch", refreshing: true, scanned: 5000 })],
  };
  assert.equal(
    describeStatus(refreshing),
    `已載入索引（建立於 ${formatDate(builtAt)}）・共 1,234 筆（D:\\）・背景更新中（已掃描 5,000 筆）`,
  );
  const fresh: SearchStatus = { ...idle, total: 10, roots: [root("D:\\", "walk", { live: "watch", millis: 2500 })] };
  assert.equal(describeStatus(fresh), "已索引 10 筆（D:\\，2.5 秒）・即時更新中");
  assert.equal(describeStatus({ ...fresh, roots: [{ ...fresh.roots[0], live: null }] }), "已索引 10 筆（D:\\，2.5 秒）");
  // 載入完成後還有位置要建立時，顯示建立進度。
  assert.match(describeStatus({ ...loaded, loading: false, current: "D:\\", scanned: 7 }), /^建立索引中：D:\\（已掃描 7 筆，已可搜尋 1,234 筆）$/);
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
