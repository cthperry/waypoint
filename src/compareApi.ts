/** 資料夾比對、SHA-256 的指令呼叫（與 api.ts 分開，避免和其他功能互相干擾）。 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { CompareOptions, CompareProgress, CompareReport } from "./lib/compare";

export interface HashResult {
  path: string;
  name: string;
  hash: string | null;
  error: string | null;
}

export interface HashProgress {
  done: number;
  total: number;
  current: string | null;
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw new Error(typeof e === "string" ? e : String(e));
  }
}

let taskSeq = 0;
/** 每個背景作業的編號，用來對應進度事件與取消。 */
export const nextTaskId = () => ++taskSeq;

export const compareApi = {
  compareFolders: (id: number, left: string, right: string, options: CompareOptions) =>
    call<CompareReport>("compare_folders", { id, left, right, options }),
  hashFiles: (id: number, paths: string[]) => call<HashResult[]>("hash_files", { id, paths }),
  cancelTask: (id: number) => call<void>("cancel_task", { id }),
  onCompareProgress: (handler: (id: number, p: CompareProgress) => void): Promise<UnlistenFn> =>
    listen<{ id: number; progress: CompareProgress }>("compare-progress", (e) => handler(e.payload.id, e.payload.progress)),
  onHashProgress: (handler: (id: number, p: HashProgress) => void): Promise<UnlistenFn> =>
    listen<{ id: number } & HashProgress>("hash-progress", (e) => handler(e.payload.id, e.payload)),
};
