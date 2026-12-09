/** 小型的開關設定，存在 localStorage；讀寫失敗時用預設值，不影響操作。 */

export interface FlagStore {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const defaultStore = (): FlagStore | null => {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
};

export function loadFlag(key: string, fallback: boolean, store: FlagStore | null = defaultStore()): boolean {
  try {
    const value = store?.getItem(`perry.${key}`);
    return value === "1" ? true : value === "0" ? false : fallback;
  } catch {
    return fallback;
  }
}

export function saveFlag(key: string, value: boolean, store: FlagStore | null = defaultStore()): void {
  try {
    store?.setItem(`perry.${key}`, value ? "1" : "0");
  } catch {
    /* 存不了就算了 */
  }
}
