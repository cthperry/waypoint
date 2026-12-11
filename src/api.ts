import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { expandListing } from "./lib/listing";

export interface FileEntry {
  name: string;
  path: string;
  isDir: boolean;
  isLink: boolean;
  hidden: boolean;
  size: number | null;
  modified: number | null;
}

export interface Crumb {
  label: string;
  path: string;
}

export interface Listing {
  path: string;
  parent: string | null;
  crumbs: Crumb[];
  entries: FileEntry[];
  /** 位於壓縮檔內時為壓縮檔路徑（唯讀）。 */
  archive?: string | null;
}

/** Rust 端 list_dir 回傳的精簡格式：各欄位分開成陣列，項目路徑由資料夾路徑加名稱組成。 */
export interface CompactListing {
  path: string;
  parent: string | null;
  crumbs: Crumb[];
  archive?: string | null;
  sep: string;
  names: string[];
  /** 位元旗標：1 資料夾、2 連結、4 隱藏。 */
  flags: number[];
  sizes: (number | null)[];
  modified: (number | null)[];
  /** 只有路徑不是「資料夾路徑 + 名稱」時才有。 */
  paths?: string[];
}

export type Side = "left" | "right";

export type SortColumn = "name" | "modified" | "type" | "size";

export interface SortSpec {
  column: SortColumn;
  descending: boolean;
}

export const defaultSort: SortSpec = { column: "name", descending: false };

export interface TabSnapshot {
  left: string;
  right: string;
  active: Side;
  /** 窗格顯示隱藏項目（Ctrl+H）；舊版工作階段沒有這兩個欄位。 */
  leftHidden?: boolean;
  rightHidden?: boolean;
  /** 舊版的工作階段沒有排序欄位。 */
  leftSort?: SortSpec;
  rightSort?: SortSpec;
}

export interface FavoriteSnapshot {
  name: string;
  path: string;
}

export interface SidebarSnapshot {
  collapsed: boolean;
  width: number;
}

export interface SessionSnapshot {
  tabs: TabSnapshot[];
  selected: number;
  favorites?: FavoriteSnapshot[];
  sidebar?: SidebarSnapshot;
}

/** 側邊欄的常用位置。 */
export interface Place {
  id: "desktop" | "documents" | "downloads" | "pictures";
  label: string;
  path: string;
}

export type TransferKind = "copy" | "move";
export type ConflictPolicy = "keepBoth" | "overwrite" | "skip";

export interface TransferJob {
  kind: TransferKind;
  sources: string[];
  destination: string;
  policy: ConflictPolicy;
  /** 複製後用 SHA-256 驗證（只對複製有效）。 */
  verify?: boolean;
}

export interface TransferProgress {
  done: number;
  total: number;
  current: string | null;
}

export interface TransferOutcome {
  succeeded: number;
  skipped: number;
  errors: string[];
  cancelled: boolean;
  verified?: number;
}

export type CaseMode = "keep" | "lower" | "upper";

export interface RenameRules {
  find: string;
  replace: string;
  useRegex: boolean;
  prefix: string;
  suffix: string;
  addNumber: boolean;
  startNumber: number;
  numberWidth: number;
  numberSeparator: string;
  case: CaseMode;
}

export interface RenamePlanItem {
  directory: string;
  oldName: string;
  newName: string;
  problem: string | null;
}

export interface RenamePlan {
  items: RenamePlanItem[];
  changed: number;
  problems: number;
  canApply: boolean;
}

export interface RenameJournal {
  applied: RenamePlanItem[];
}

export interface ClipFiles {
  paths: string[];
  /** true 表示剪下（貼上時移動）。 */
  cut: boolean;
}

export interface LockHolder {
  pid: number;
  name: string;
}

export interface DeleteFailure {
  /** 選取的項目（重試時重新刪除這一項）。 */
  item: string;
  /** 實際刪不掉的檔案。 */
  path: string;
  error: string;
  holders: LockHolder[];
}

export interface DeleteOutcome {
  deleted: number;
  failure: DeleteFailure | null;
  remaining: string[];
  cancelled: boolean;
}

export interface TrashOutcome {
  trashed: string[];
  errors: string[];
  cancelled: boolean;
}

export interface Measure {
  files: number;
  folders: number;
  bytes: number;
}

export interface JournalState {
  undo: string | null;
  redo: string | null;
}

export interface UndoResult {
  label: string | null;
  /** 受影響的資料夾（需要重新整理）。 */
  folders: string[];
  error: string | null;
  state: JournalState;
}

/** 指令失敗時 Rust 端回傳的是字串，統一包成 Error。 */
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw new Error(typeof e === "string" ? e : String(e));
  }
}

export interface Drive {
  path: string;
  label: string;
  kind: "fixed" | "removable" | "network" | "cdrom" | "ram" | "other";
  total: number | null;
  free: number | null;
}

export const api = {
  listDrives: () => call<Drive[]>("list_drives"),
  userPlaces: () => call<Place[]>("user_places"),
  defaultPaths: () => call<{ home: string; downloads: string }>("default_paths"),
  listDir: async (path: string, showHidden: boolean) => expandListing(await call<CompactListing>("list_dir", { path, showHidden })),
  loadSession: () => call<SessionSnapshot | null>("load_session"),
  saveSession: (snapshot: SessionSnapshot) => call<void>("save_session", { snapshot }),
  countConflicts: (job: TransferJob) => call<number>("count_conflicts", { job }),
  runTransfer: (id: number, job: TransferJob) => call<TransferOutcome>("run_transfer", { id, job }),
  cancelTransfers: () => call<void>("cancel_transfers"),
  planRename: (sources: string[], rules: RenameRules) => call<RenamePlan>("plan_rename", { sources, rules }),
  applyRename: (sources: string[], rules: RenameRules) => call<RenameJournal>("apply_rename", { sources, rules }),
  deleteToTrash: (id: number, paths: string[]) => call<TrashOutcome>("delete_to_trash", { id, paths }),
  deletePermanently: (id: number, paths: string[]) => call<DeleteOutcome>("delete_permanently", { id, paths }),
  measureItems: (paths: string[]) => call<Measure>("measure_items", { paths }),
  createFolder: (dir: string) => call<string>("create_folder", { dir }),
  renameItem: (path: string, newName: string) => call<string>("rename_item", { path, newName }),
  clipboardWrite: (files: ClipFiles) => call<void>("clipboard_write", { files }),
  clipboardRead: () => call<ClipFiles | null>("clipboard_read"),
  clipboardClearCut: (paths: string[]) => call<void>("clipboard_clear_cut", { paths }),
  journalState: () => call<JournalState>("journal_state"),
  undo: () => call<UndoResult>("undo_last"),
  redo: () => call<UndoResult>("redo_last"),
  openItem: (path: string) => call<void>("open_item", { path }),
  revealItem: (path: string) => call<void>("reveal_item", { path }),
  onTransferProgress: (handler: (id: number, p: TransferProgress) => void): Promise<UnlistenFn> =>
    listen<{ id: number; progress: TransferProgress }>("transfer-progress", (e) => handler(e.payload.id, e.payload.progress)),
};

export const defaultRules: RenameRules = {
  find: "",
  replace: "",
  useRegex: false,
  prefix: "",
  suffix: "",
  addNumber: false,
  startNumber: 1,
  numberWidth: 3,
  numberSeparator: "_",
  case: "keep",
};
