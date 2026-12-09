const UNITS = ["KB", "MB", "GB", "TB"];

/** 把位元組數轉成 KB、MB 等易讀格式（以 1024 為單位）。 */
export function formatSize(bytes: number | null | undefined): string {
  if (bytes == null) return "";
  if (bytes < 1024) return `${bytes} B`;
  let value = bytes;
  let unit = -1;
  do {
    value /= 1024;
    unit++;
  } while (value >= 1024 && unit < UNITS.length - 1);
  const rounded = Math.round(value * 10) / 10;
  return `${rounded % 1 === 0 ? rounded.toFixed(0) : rounded.toFixed(1)} ${UNITS[unit]}`;
}

const pad = (n: number) => String(n).padStart(2, "0");

/** 修改日期：2026/12/09 22:34 */
export function formatDate(ms: number | null | undefined): string {
  if (ms == null) return "";
  const d = new Date(ms);
  return `${d.getFullYear()}/${pad(d.getMonth() + 1)}/${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 類型欄：資料夾，或副檔名（大寫）加「檔案」。 */
export function typeLabel(name: string, isDir: boolean): string {
  if (isDir) return "資料夾";
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || dot === name.length - 1) return "檔案";
  return `${name.slice(dot + 1).toUpperCase()} 檔案`;
}
