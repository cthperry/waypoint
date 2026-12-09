/** 可以當成資料夾瀏覽的壓縮檔（目前只支援 ZIP）。 */
export function isArchiveName(name: string): boolean {
  return name.length > 4 && name.toLowerCase().endsWith(".zip");
}

/** 路徑的最後一段名稱（Windows 與 / 分隔都可）。 */
export function baseName(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  return trimmed.split(/[\\/]/).pop() || path;
}

/** 文字的行數；結尾的換行不另算一行。 */
export function countLines(text: string): number {
  if (text === "") return 1;
  let n = 1;
  for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 10) n++;
  return text.endsWith("\n") ? n - 1 : n;
}

/** 行號欄的內容：1 到 count，每行一個。 */
export function lineNumbers(count: number): string {
  const out: string[] = new Array(count);
  for (let i = 0; i < count; i++) out[i] = String(i + 1);
  return out.join("\n");
}

/** 預覽時上下移動游標：不超出清單範圍。 */
export function stepIndex(index: number, delta: number, length: number): number {
  if (length <= 0) return 0;
  return Math.max(0, Math.min(length - 1, index + delta));
}
