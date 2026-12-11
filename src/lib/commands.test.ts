import { test } from "node:test";
import assert from "node:assert/strict";
import {
  findByKey,
  formatChord,
  fuzzyMatch,
  matchesChord,
  parseChord,
  pushRecent,
  rankCommands,
  shortcutLabel,
  type Command,
  type KeyLike,
} from "./commands.ts";

const key = (k: string, mods: Partial<KeyLike> = {}): KeyLike => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, ...mods });

test("parseChord 解析修飾鍵與按鍵", () => {
  assert.deepEqual(parseChord("Ctrl+Shift+P"), { ctrl: true, shift: true, alt: false, key: "p" });
  assert.deepEqual(parseChord("Alt+ArrowUp"), { ctrl: false, shift: false, alt: true, key: "arrowup" });
  assert.deepEqual(parseChord("F5"), { ctrl: false, shift: false, alt: false, key: "f5" });
  assert.deepEqual(parseChord("Ctrl++"), { ctrl: true, shift: false, alt: false, key: "+" });
});

test("matchesChord：修飾鍵必須完全相同，字母不分大小寫", () => {
  assert.ok(matchesChord(key("P", { ctrlKey: true, shiftKey: true }), "Ctrl+Shift+P"));
  assert.ok(!matchesChord(key("p", { ctrlKey: true }), "Ctrl+Shift+P"));
  assert.ok(!matchesChord(key("p", { ctrlKey: true, shiftKey: true, altKey: true }), "Ctrl+Shift+P"));
  assert.ok(matchesChord(key("F5"), "F5"));
  assert.ok(!matchesChord(key("F5", { shiftKey: true }), "F5"));
  assert.ok(matchesChord(key("Backspace"), "Backspace"));
  assert.ok(!matchesChord(key("t", { ctrlKey: true, metaKey: true }), "Ctrl+T"));
});

test("matchesChord：數字與字母也比對實體按鍵（輸入法或 Shift 改變字元時）", () => {
  assert.ok(matchesChord(key("1", { ctrlKey: true, code: "Digit1" }), "Ctrl+1"));
  assert.ok(matchesChord(key("!", { ctrlKey: true, code: "Digit1" }), "Ctrl+1"));
  assert.ok(matchesChord(key("ㄅ", { ctrlKey: true, code: "KeyB" }), "Ctrl+B"));
  assert.ok(!matchesChord(key("2", { ctrlKey: true, code: "Digit2" }), "Ctrl+1"));
});

test("formatChord 與 shortcutLabel 的顯示文字", () => {
  assert.equal(formatChord("Alt+ArrowUp"), "Alt+↑");
  assert.equal(formatChord("Ctrl+Shift+t"), "Ctrl+Shift+T");
  assert.equal(formatChord("Delete"), "Delete");
  assert.equal(formatChord("f2"), "F2");
  assert.equal(shortcutLabel({ keys: ["Alt+ArrowUp", "Backspace"] }), "Alt+↑");
  assert.equal(shortcutLabel({ hintKey: "Space" }), "Space");
  assert.equal(shortcutLabel({}), undefined);
});

test("fuzzyMatch：依序符合才算、整段包含分數最高", () => {
  assert.equal(fuzzyMatch("xyz", "複製到另一側"), null);
  const exact = fuzzyMatch("複製", "複製到另一側");
  assert.deepEqual(exact?.positions, [0, 1]);
  const scattered = fuzzyMatch("複側", "複製到另一側");
  assert.deepEqual(scattered?.positions, [0, 5]);
  assert.ok(exact!.score > scattered!.score);
  // 不分大小寫、忽略空白
  assert.deepEqual(fuzzyMatch("s H", "SHA-256")?.positions, [0, 1]);
  // 英文縮寫對到詞首
  assert.deepEqual(fuzzyMatch("cp", "copyPath")?.positions, [0, 4]);
  assert.deepEqual(fuzzyMatch("", "任何文字"), { score: 0, positions: [] });
});

type Ctx = { tabs: number };
const noop = () => {};
const commands: Command<Ctx>[] = [
  { id: "file.copy", title: "複製到另一側", category: "檔案", keys: ["F5"], keywords: ["copy"], run: noop },
  { id: "file.move", title: "移動到另一側", category: "檔案", keys: ["F6"], keywords: ["move"], run: noop },
  { id: "tab.close", title: "關閉分頁", category: "分頁", keys: ["Ctrl+W"], global: true, enabled: (c) => c.tabs > 1, run: noop },
  { id: "tab.reopen", title: "重新開啟關閉的分頁", category: "分頁", keys: ["Ctrl+Shift+T"], global: true, run: noop },
  { id: "palette", title: "命令面板", category: "檢視", keys: ["Ctrl+Shift+P"], global: true, hideInPalette: true, run: noop },
  { id: "file.copyPath", title: "複製路徑", category: "檔案", keys: ["Ctrl+Shift+C"], keywords: ["copy path"], run: noop },
];

test("rankCommands：模糊比對名稱、分類與英文關鍵字", () => {
  const ids = (q: string, ctx: Ctx = { tabs: 2 }) => rankCommands(commands, q, ctx).map((r) => r.command.id);
  // 同樣整段包含時，名稱較短的排前面
  assert.deepEqual(ids("複製"), ["file.copyPath", "file.copy"]);
  assert.deepEqual(ids("另一側"), ["file.copy", "file.move"]);
  assert.deepEqual(ids("move"), ["file.move"]);
  assert.ok(ids("分頁").includes("tab.close"));
  // 分類加名稱也能找到
  assert.deepEqual(ids("分頁重新"), ["tab.reopen"]);
  // 不列在面板中的指令
  assert.ok(!ids("命令").includes("palette"));
  // 停用的指令排在後面
  const disabled = rankCommands(commands, "分頁", { tabs: 1 });
  assert.equal(disabled.at(-1)?.command.id, "tab.close");
  assert.equal(disabled.at(-1)?.enabled, false);
});

test("rankCommands：空白查詢時最近用過的排最前面", () => {
  const ranked = rankCommands(commands, "", { tabs: 2 }, ["tab.reopen", "file.move"]).map((r) => r.command.id);
  assert.deepEqual(ranked.slice(0, 3), ["tab.reopen", "file.move", "file.copy"]);
  assert.equal(ranked.length, commands.length - 1);
});

test("findByKey：onlyGlobal 時忽略窗格指令；停用的指令仍會對到（由 run 自己提示）", () => {
  assert.equal(findByKey(commands, key("F5"))?.id, "file.copy");
  assert.equal(findByKey(commands, key("F5"), true), undefined);
  assert.equal(findByKey(commands, key("w", { ctrlKey: true }), true)?.id, "tab.close");
  assert.equal(findByKey(commands, key("T", { ctrlKey: true, shiftKey: true }), true)?.id, "tab.reopen");
  assert.equal(findByKey(commands, key("x", { ctrlKey: true })), undefined);
});

test("pushRecent：移到最前面、不重複、限制數量", () => {
  assert.deepEqual(pushRecent(["a", "b", "c"], "b"), ["b", "a", "c"]);
  assert.deepEqual(pushRecent(["a", "b"], "c", 2), ["c", "a"]);
});
