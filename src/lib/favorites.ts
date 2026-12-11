/** 我的最愛清單的操作（不可變，每個動作回傳新的陣列）。 */
import { samePath } from "./navigator.ts";

export interface Favorite {
  name: string;
  path: string;
}

/** 資料夾的預設顯示名稱：最後一段；磁碟根目錄顯示「C:」。 */
export function defaultFavoriteName(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  if (/^[a-z]:$/i.test(trimmed)) return trimmed.toUpperCase();
  return trimmed.split(/[\\/]/).pop() || path;
}

export function indexOfFavorite(list: readonly Favorite[], path: string): number {
  return list.findIndex((f) => samePath(f.path, path));
}

/** 加到最後（或 at 的位置）；已經在清單中就不重複加入，回傳原本的清單。 */
export function addFavorite(list: readonly Favorite[], path: string, at = list.length, name?: string): Favorite[] {
  if (!path.trim() || indexOfFavorite(list, path) >= 0) return [...list];
  const next = [...list];
  next.splice(Math.max(0, Math.min(at, next.length)), 0, { name: name?.trim() || defaultFavoriteName(path), path });
  return next;
}

/** 把 from 的項目移到 to 的位置（to 是移動後的索引）。超出範圍時不變。 */
export function moveFavorite(list: readonly Favorite[], from: number, to: number): Favorite[] {
  if (from < 0 || from >= list.length) return [...list];
  const target = Math.max(0, Math.min(to, list.length - 1));
  if (target === from) return [...list];
  const next = [...list];
  const [item] = next.splice(from, 1);
  next.splice(target, 0, item);
  return next;
}

/**
 * 拖放時的目的位置：拖到第 over 個項目的上半部放在它前面，下半部放在它後面。
 * 回傳移除原項目之後的索引，可以直接給 moveFavorite。
 */
export function dropIndex(from: number, over: number, after: boolean): number {
  const slot = over + (after ? 1 : 0);
  return slot > from ? slot - 1 : slot;
}

export interface Removal {
  list: Favorite[];
  removed: Favorite;
  index: number;
}

export function removeFavorite(list: readonly Favorite[], index: number): Removal | null {
  if (index < 0 || index >= list.length) return null;
  const next = [...list];
  const [removed] = next.splice(index, 1);
  return { list: next, removed, index };
}

/** 復原移除：放回原本的位置（期間若已重新加入同一個資料夾則不重複）。 */
export function undoRemoval(list: readonly Favorite[], removal: Pick<Removal, "removed" | "index">): Favorite[] {
  if (indexOfFavorite(list, removal.removed.path) >= 0) return [...list];
  const next = [...list];
  next.splice(Math.min(removal.index, next.length), 0, removal.removed);
  return next;
}

/** 改名；空白名稱改回預設名稱。 */
export function renameFavorite(list: readonly Favorite[], index: number, name: string): Favorite[] {
  return list.map((f, i) => (i === index ? { ...f, name: name.trim() || defaultFavoriteName(f.path) } : f));
}

/** 最近關閉的分頁（Ctrl+Shift+T 重新開啟）。 */
export function pushClosed<T>(stack: readonly T[], item: T, limit = 20): T[] {
  return [...stack, item].slice(-limit);
}
