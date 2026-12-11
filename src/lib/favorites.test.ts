import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addFavorite,
  defaultFavoriteName,
  dropIndex,
  moveFavorite,
  pushClosed,
  removeFavorite,
  renameFavorite,
  undoRemoval,
  type Favorite,
} from "./favorites.ts";

const fav = (name: string): Favorite => ({ name, path: `C:\\${name}` });
const names = (list: Favorite[]) => list.map((f) => f.name);

test("defaultFavoriteName", () => {
  assert.equal(defaultFavoriteName("C:\\Users\\perry\\文件"), "文件");
  assert.equal(defaultFavoriteName("C:\\Users\\perry\\"), "perry");
  assert.equal(defaultFavoriteName("d:\\"), "D:");
  assert.equal(defaultFavoriteName("\\\\nas\\share"), "share");
});

test("addFavorite：加到最後或指定位置，不重複（不分大小寫）", () => {
  let list = addFavorite([], "C:\\A");
  list = addFavorite(list, "C:\\B");
  assert.deepEqual(names(list), ["A", "B"]);
  assert.deepEqual(names(addFavorite(list, "c:\\a\\")), ["A", "B"]);
  assert.deepEqual(names(addFavorite(list, "C:\\C", 0)), ["C", "A", "B"]);
  assert.deepEqual(names(addFavorite(list, "C:\\C", 1, "  自訂 ")), ["A", "自訂", "B"]);
  assert.deepEqual(names(addFavorite(list, "   ")), ["A", "B"]);
});

test("moveFavorite 與 dropIndex：拖放重新排序", () => {
  const list = [fav("A"), fav("B"), fav("C"), fav("D")];
  assert.deepEqual(names(moveFavorite(list, 0, 2)), ["B", "C", "A", "D"]);
  assert.deepEqual(names(moveFavorite(list, 3, 0)), ["D", "A", "B", "C"]);
  assert.deepEqual(names(moveFavorite(list, 1, 99)), ["A", "C", "D", "B"]);
  assert.deepEqual(names(moveFavorite(list, 9, 0)), ["A", "B", "C", "D"]);
  // 拖 A 到 C 的下半部 → 放在 C 後面
  assert.deepEqual(names(moveFavorite(list, 0, dropIndex(0, 2, true))), ["B", "C", "A", "D"]);
  // 拖 D 到 B 的上半部 → 放在 B 前面
  assert.deepEqual(names(moveFavorite(list, 3, dropIndex(3, 1, false))), ["A", "D", "B", "C"]);
  // 拖到自己身上不變
  assert.deepEqual(names(moveFavorite(list, 1, dropIndex(1, 1, false))), ["A", "B", "C", "D"]);
  assert.deepEqual(names(moveFavorite(list, 1, dropIndex(1, 1, true))), ["A", "B", "C", "D"]);
  // 原陣列不被修改
  assert.deepEqual(names(list), ["A", "B", "C", "D"]);
});

test("removeFavorite 與 undoRemoval：放回原位，已重新加入就不重複", () => {
  const list = [fav("A"), fav("B"), fav("C")];
  const removal = removeFavorite(list, 1)!;
  assert.deepEqual(names(removal.list), ["A", "C"]);
  assert.equal(removal.removed.name, "B");
  assert.deepEqual(names(undoRemoval(removal.list, removal)), ["A", "B", "C"]);
  // 期間又刪掉其他項目時，放到不超出範圍的位置
  assert.deepEqual(names(undoRemoval([fav("A")], { removed: fav("Z"), index: 5 })), ["A", "Z"]);
  assert.deepEqual(names(undoRemoval(list, removal)), ["A", "B", "C"]);
  assert.equal(removeFavorite(list, 3), null);
});

test("renameFavorite：空白名稱改回預設", () => {
  const list = [fav("A"), fav("B")];
  assert.deepEqual(names(renameFavorite(list, 1, " 報告 ")), ["A", "報告"]);
  assert.deepEqual(names(renameFavorite(renameFavorite(list, 0, "X"), 0, "  ")), ["A", "B"]);
});

test("pushClosed：只保留最近的幾個", () => {
  assert.deepEqual(pushClosed([1, 2, 3], 4, 3), [2, 3, 4]);
  assert.deepEqual(pushClosed([], "a"), ["a"]);
});
