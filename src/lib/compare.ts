/** 資料夾比對結果的型別與純函式：把結果轉成每列的標示、要選取的項目、統計文字。 */

export type CompareStatus = "leftOnly" | "rightOnly" | "same" | "different";
export type CompareSide = "left" | "right";

export interface CompareCounts {
  leftOnly: number;
  rightOnly: number;
  same: number;
  different: number;
}

export interface CompareOptions {
  /** 往下比對兩側都有的子資料夾。 */
  recursive: boolean;
  /** 大小相同的檔案再比對 SHA-256。 */
  content: boolean;
}

export interface CompareItem {
  name: string;
  isDir: boolean;
  status: CompareStatus;
  left: string | null;
  right: string | null;
  /** 往下比對過的資料夾：底下所有項目的統計。 */
  counts: CompareCounts | null;
}

export interface FolderSummary {
  relative: string;
  counts: CompareCounts;
}

export interface CompareReport {
  left: string;
  right: string;
  options: CompareOptions;
  items: CompareItem[];
  counts: CompareCounts;
  total: CompareCounts;
  folders: FolderSummary[];
  errors: string[];
}

export interface CompareProgress {
  phase: "scan" | "hash";
  done: number;
  total: number;
  current: string | null;
}

/** 窗格中每一列的比對標示。 */
export interface RowMark {
  status: CompareStatus;
  title: string;
}

export const STATUS_LABEL: Record<CompareStatus, string> = {
  leftOnly: "只在左側",
  rightOnly: "只在右側",
  different: "不同",
  same: "相同",
};

/** 標示表用的鍵：去掉結尾分隔符號、不分大小寫。 */
export const markKey = (path: string) => path.replace(/[\\/]+$/, "").toLowerCase();

export const differences = (c: CompareCounts) => c.leftOnly + c.rightOnly + c.different;

/** 「只在左側 1・只在右側 2・不同 3・相同 4」，數量為 0 的項目省略（全為 0 時顯示「沒有項目」）。 */
export function countsText(c: CompareCounts, separator = "・"): string {
  const parts = (Object.keys(STATUS_LABEL) as CompareStatus[])
    .filter((s) => c[s] > 0)
    .map((s) => `${STATUS_LABEL[s]} ${c[s]}`);
  return parts.length ? parts.join(separator) : "沒有項目";
}

function rowTitle(item: CompareItem): string {
  if (item.isDir && item.status === "same" && !item.counts) return "兩側都有這個資料夾（未比對裡面的內容）";
  const label = STATUS_LABEL[item.status];
  if (item.counts && differences(item.counts) > 0) return `${label}（資料夾內：${countsText(item.counts, "、")}）`;
  if (item.status === "different" && item.left && item.right && !item.isDir) return "兩側都有，但大小、修改時間或內容不同";
  return label;
}

/** 某一側窗格的標示表：鍵為 markKey(路徑)。 */
export function buildMarks(report: CompareReport, side: CompareSide): Map<string, RowMark> {
  const marks = new Map<string, RowMark>();
  for (const item of report.items) {
    const path = item[side];
    if (path) marks.set(markKey(path), { status: item.status, title: rowTitle(item) });
  }
  return marks;
}

/** 「選取不同與僅單側的項目」：左側選只在左側＋不同，右側選只在右側＋不同。 */
export function pathsToSelect(report: CompareReport, side: CompareSide): string[] {
  const only: CompareStatus = side === "left" ? "leftOnly" : "rightOnly";
  return report.items
    .filter((i) => i.status === only || i.status === "different")
    .map((i) => i[side])
    .filter((p): p is string => !!p);
}

/** 只顯示差異時，這一列要不要藏起來（只藏確定相同的項目，比對後新增的項目照樣顯示）。 */
export function hiddenWhenDiffOnly(mark: RowMark | undefined): boolean {
  return mark?.status === "same";
}

/** 有差異的子資料夾，依路徑排序（核心已排序，這裡只篩選）。 */
export function foldersWithDifferences(report: CompareReport): FolderSummary[] {
  return report.folders.filter((f) => differences(f.counts) > 0);
}

/** 把比對結果中的相對路徑接到某一側的資料夾後面。 */
export function joinRelative(base: string, relative: string): string {
  const sep = base.includes("\\") || relative.includes("\\") ? "\\" : "/";
  const tail = relative.replace(/[\\/]+/g, sep).replace(/^[\\/]+/, "");
  return /[\\/]$/.test(base) ? base + tail : base + sep + tail;
}

/** 進度文字。 */
export function progressText(p: CompareProgress | null): string {
  if (!p) return "比對中…";
  if (p.phase === "scan") return `掃描中…已讀 ${p.done} 個資料夾${p.current ? `（${p.current}）` : ""}`;
  const percent = p.total > 0 ? Math.floor((p.done / p.total) * 100) : 100;
  return `比對內容 ${percent}%${p.current ? `（${p.current}）` : ""}`;
}
