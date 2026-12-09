import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export interface ArchiveSummaryEntry {
  name: string;
  isDir: boolean;
  size: number;
  compressedSize: number;
  modified: number | null;
}

export interface ArchiveSummary {
  entries: ArchiveSummaryEntry[];
  totalEntries: number;
  totalSize: number;
  totalCompressed: number;
  truncated: boolean;
}

export type PreviewContent =
  | { kind: "image" | "pdf" | "audio" | "video"; src: string }
  | { kind: "text"; text: string; encoding: string; truncated: boolean }
  | ({ kind: "archive" } & ArchiveSummary)
  | { kind: "folder"; folders: number; files: number; totalSize: number; truncated: boolean }
  | { kind: "none"; reason: string | null };

export interface PreviewData {
  name: string;
  path: string;
  isDir: boolean;
  size: number | null;
  modified: number | null;
  created: number | null;
  inArchive: boolean;
  content: PreviewContent;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw new Error(typeof e === "string" ? e : String(e));
  }
}

export const previewApi = {
  preview: (path: string) => call<PreviewData>("preview_item", { path }),
  openArchiveEntry: (path: string) => call<void>("open_archive_entry", { path }),
  /** 解壓縮整個壓縮檔到 destination 底下的新資料夾，回傳資料夾名稱。 */
  extractArchive: (archive: string, destination: string) => call<string>("extract_archive", { archive, destination }),
};

/** 本機檔案路徑轉成 WebView 可以載入的 asset 網址。 */
export const assetUrl = (path: string) => convertFileSrc(path);
