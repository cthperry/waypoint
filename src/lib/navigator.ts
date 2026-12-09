/** 單一窗格的瀏覽紀錄：目前路徑、上一頁、下一頁。不可變物件，每個動作回傳新的狀態。 */
export interface NavState {
  path: string;
  back: string[];
  forward: string[];
}

const MAX_HISTORY = 100;

export const samePath = (a: string, b: string) =>
  a.replace(/[\\/]+$/, "").toLowerCase() === b.replace(/[\\/]+$/, "").toLowerCase();

export function createNav(path: string): NavState {
  return { path, back: [], forward: [] };
}

/** 前往新路徑；與目前路徑相同時只更新寫法，不加入紀錄。 */
export function visit(nav: NavState, path: string): NavState {
  if (samePath(nav.path, path)) return { ...nav, path };
  return { path, back: [...nav.back, nav.path].slice(-MAX_HISTORY), forward: [] };
}

export function goBack(nav: NavState): NavState | null {
  if (nav.back.length === 0) return null;
  return { path: nav.back[nav.back.length - 1], back: nav.back.slice(0, -1), forward: [nav.path, ...nav.forward] };
}

export function goForward(nav: NavState): NavState | null {
  if (nav.forward.length === 0) return null;
  return { path: nav.forward[0], back: [...nav.back, nav.path], forward: nav.forward.slice(1) };
}
