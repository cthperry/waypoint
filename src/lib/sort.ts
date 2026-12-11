import type { FileEntry, SortColumn, SortSpec } from "../api.ts";

/** 副檔名（類型欄排序用）；資料夾與沒有副檔名的檔案為空字串。 */
function extension(entry: FileEntry): string {
  if (entry.isDir) return "";
  const dot = entry.name.lastIndexOf(".");
  return dot <= 0 || dot === entry.name.length - 1 ? "" : entry.name.slice(dot + 1).toLowerCase();
}

/**
 * 依欄位排序，資料夾一律在前（和 Windows 檔案總管相同，遞減時也一樣）。
 *
 * 輸入必須是 Rust 端排好的順序（資料夾在前、名稱自然排序），值相同時用原本的位置排，
 * 所以不必在介面再做一次自然排序的字串比較；十萬個項目也只要幾十毫秒（見 sort.test.ts 的量測）。
 */
export function sortEntries(entries: FileEntry[], spec: SortSpec): FileEntry[] {
  const { column, descending } = spec;
  if (column === "name" && !descending) return entries;
  const n = entries.length;
  const dirs = new Uint8Array(n);
  for (let i = 0; i < n; i++) dirs[i] = entries[i].isDir ? 0 : 1;
  const sign = descending ? -1 : 1;
  const order = new Array<number>(n);
  for (let i = 0; i < n; i++) order[i] = i;

  if (column === "type") {
    const keys = entries.map(extension);
    order.sort((a, b) => dirs[a] - dirs[b] || sign * (keys[a] < keys[b] ? -1 : keys[a] > keys[b] ? 1 : a - b));
  } else if (column === "name") {
    order.sort((a, b) => dirs[a] - dirs[b] || sign * (a - b));
  } else {
    const keys = new Float64Array(n);
    for (let i = 0; i < n; i++) {
      const value = column === "size" ? entries[i].size : entries[i].modified;
      keys[i] = value ?? -1;
    }
    order.sort((a, b) => dirs[a] - dirs[b] || sign * (keys[a] - keys[b] || a - b));
  }
  return order.map((i) => entries[i]);
}

/** 點欄位標題：同一欄就反轉方向，換欄則從遞增開始（日期與大小從新／大的開始，和檔案總管相同）。 */
export function nextSort(current: SortSpec, column: SortColumn): SortSpec {
  if (current.column === column) return { column, descending: !current.descending };
  return { column, descending: column === "modified" || column === "size" };
}
