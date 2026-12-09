import { test } from "node:test";
import assert from "node:assert/strict";
import { isArchiveName, baseName, countLines, lineNumbers, stepIndex } from "./preview.ts";

test("isArchiveName only accepts .zip files", () => {
  assert.ok(isArchiveName("a.ZIP"));
  assert.ok(!isArchiveName(".zip"));
  assert.ok(!isArchiveName("a.zip.txt"));
});

test("baseName handles trailing separators", () => {
  assert.equal(baseName("C:\\a\\b.zip\\inner\\"), "inner");
  assert.equal(baseName("C:\\a\\b.zip"), "b.zip");
});

test("line counting and numbers", () => {
  assert.equal(countLines("a\nb\n"), 2);
  assert.equal(countLines("a\r\nb"), 2);
  assert.equal(countLines(""), 1);
  assert.equal(lineNumbers(3), "1\n2\n3");
});

test("stepIndex stays within the list", () => {
  assert.equal(stepIndex(0, -1, 5), 0);
  assert.equal(stepIndex(4, 1, 5), 4);
  assert.equal(stepIndex(2, 1, 5), 3);
  assert.equal(stepIndex(0, 1, 0), 0);
});
