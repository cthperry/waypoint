/** 同步瀏覽：作用中的窗格從 from 走到 to，算出另一側（目前在 other）應該走到哪裡。 */

interface SplitPath {
  root: string;
  parts: string[];
}

const ROOT = /^(?:[a-zA-Z]:[\\/]?|[\\/]{2}[^\\/]+[\\/]+[^\\/]+[\\/]?|[\\/])/;

/** 拆成根目錄（C:\、\\server\share\、/）與各層名稱；不是絕對路徑時回傳 null。 */
export function splitPath(path: string): SplitPath | null {
  const match = ROOT.exec(path);
  if (!match) return null;
  const sep = path.includes("\\") ? "\\" : "/";
  let root = match[0];
  if (!/[\\/]$/.test(root)) root += sep;
  const parts = path
    .slice(match[0].length)
    .split(/[\\/]+/)
    .filter((p) => p.length > 0);
  return { root, parts };
}

const same = (a: string, b: string) => a.replace(/[\\/]+/g, "\\").toLowerCase() === b.replace(/[\\/]+/g, "\\").toLowerCase();

/**
 * 依 from → to 的相對變化（往上幾層、再往下哪些資料夾）套用到 other。
 * 例：from = C:\a、to = C:\a\b，other = D:\x → D:\x\b；from = C:\a\b、to = C:\a，other = D:\x\y → D:\x。
 * 兩者不在同一個根目錄、或另一側沒有那麼多層可以往上時回傳 null。
 */
export function mirrorNavigation(from: string, to: string, other: string): string | null {
  const a = splitPath(from);
  const b = splitPath(to);
  const o = splitPath(other);
  if (!a || !b || !o || !same(a.root, b.root)) return null;

  let common = 0;
  while (common < a.parts.length && common < b.parts.length && same(a.parts[common], b.parts[common])) common++;
  const up = a.parts.length - common;
  const down = b.parts.slice(common);
  if (up > o.parts.length) return null;

  const parts = [...o.parts.slice(0, o.parts.length - up), ...down];
  const sep = other.includes("\\") ? "\\" : "/";
  return o.root + parts.join(sep);
}

/** 提示文字用：路徑的最後一段名稱（例如進入的子資料夾名稱）。 */
export function lastSegment(path: string): string {
  const parts = splitPath(path)?.parts ?? [];
  return parts[parts.length - 1] ?? path;
}
