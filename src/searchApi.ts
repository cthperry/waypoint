import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { SearchQueryOptions, SearchResponse, SearchStatus } from "./lib/search";

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw new Error(typeof e === "string" ? e : String(e));
  }
}

/** 檔名搜尋的指令（Rust 端在 src-tauri/src/search_cmd.rs）。 */
export const searchApi = {
  /** roots 為 null 時索引預設位置（Windows：所有本機磁碟）；add 為 true 時只加入新位置。 */
  start: (roots: string[] | null, add: boolean) => call<SearchStatus>("search_start", { roots, add }),
  status: () => call<SearchStatus>("search_status"),
  cancel: () => call<void>("search_cancel"),
  query: (text: string, options: SearchQueryOptions) => call<SearchResponse>("search_query", { text, options }),
  /** 記下從搜尋結果開啟或跳過去的項目（常用的之後排前面）。 */
  recordOpen: (path: string) => call<void>("search_record_open", { path }),
  /** 由索引算出資料夾大小（底下所有檔案的總和）；不在索引裡或有檔案大小未知時是 null。 */
  folderSizeFromIndex: (path: string) => call<number | null>("folder_size_from_index", { path }),
  onStatus: (handler: (s: SearchStatus) => void): Promise<UnlistenFn> =>
    listen<SearchStatus>("search-status", (e) => handler(e.payload)),
};
