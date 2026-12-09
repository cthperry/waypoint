/** 整台電腦檔名搜尋的資料型別與不依賴畫面的小工具。 */

export interface SearchHit {
  name: string;
  path: string;
  folder: string;
  isDir: boolean;
  hidden: boolean;
  size: number | null;
  modified: number | null;
}

export interface SearchRootInfo {
  path: string;
  entries: number;
  method: "mft" | "walk";
  millis: number;
  memoryMb: number;
}

export interface SearchStatus {
  building: boolean;
  current: string | null;
  scanned: number;
  pending: string[];
  roots: SearchRootInfo[];
  total: number;
}

export interface SearchResponse {
  total: number;
  hits: SearchHit[];
  millis: number;
  indexed: number;
  building: boolean;
  scopeIndexed: boolean;
  incomplete: boolean;
  error: string | null;
}

export interface SearchQueryOptions {
  limit?: number;
  zhuyin?: boolean;
  scope?: string | null;
  utcOffsetMinutes?: number;
}

/** 千分位：1234567 → 1,234,567 */
export const formatCount = (n: number) => n.toLocaleString("en-US");

/** 索引狀態的一行說明。 */
export function describeStatus(status: SearchStatus | null): string {
  if (!status) return "讀取索引狀態中…";
  if (status.building) {
    const where = status.current ? `：${status.current}` : "";
    const waiting = status.pending.length > 0 ? `，還有 ${status.pending.length} 個位置排隊` : "";
    const ready = status.total > 0 ? `，已可搜尋 ${formatCount(status.total)} 筆` : "";
    return `建立索引中${where}（已掃描 ${formatCount(status.scanned)} 筆${waiting}${ready}）`;
  }
  if (status.roots.length === 0) return "尚未建立索引";
  const seconds = Math.max(...status.roots.map((r) => r.millis)) / 1000;
  return `已索引 ${formatCount(status.total)} 筆（${status.roots.map((r) => r.path).join("、")}，${seconds.toFixed(1)} 秒）`;
}

/** 有 Windows 磁碟根目錄是逐一掃描建立的：以系統管理員身分執行可改用 NTFS 快速索引。 */
export function canUseFastIndex(status: SearchStatus | null): boolean {
  return !!status?.roots.some((r) => r.method === "walk" && /^[A-Za-z]:\\?$/.test(r.path));
}

/** 搜尋結果摘要。 */
export function describeResult(result: SearchResponse, shown: number): string {
  if (result.error) return result.error;
  const partial = result.incomplete ? "（部分項目的大小或日期還沒讀取，再搜尋一次會更完整）" : "";
  if (result.total === 0) return (result.building ? "目前還沒找到（索引仍在建立中）" : "沒有符合的項目") + partial;
  const more = result.total > shown ? `，顯示前 ${formatCount(shown)} 筆` : "";
  return `找到 ${formatCount(result.total)} 筆${more}・${result.millis.toFixed(0)} ms${partial}`;
}

/** 游標移動並夾在範圍內；清單是空的時回傳 0。 */
export function clampCursor(index: number, length: number): number {
  if (length <= 0) return 0;
  return Math.max(0, Math.min(length - 1, index));
}

/** 本地時間與 UTC 的差（分鐘），給 dm: 日期條件用；台灣是 480。 */
export const utcOffsetMinutes = (date = new Date()) => -date.getTimezoneOffset();
