import { useCallback, useEffect, useState, type ReactNode } from "react";
import { api, type DeleteFailure, type JournalState, type Measure, type TransferKind, type TransferOutcome } from "../api";
import { markKey } from "../lib/compare";
import { ConfirmPermanentDelete, DeleteFailureDialog } from "./DeleteDialogs";
import type { PaneHandle } from "./Pane";

const parentOf = (path: string) => {
  const trimmed = path.replace(/[\\/]+$/, "");
  const i = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  if (i < 0) return trimmed;
  const head = trimmed.slice(0, i);
  return /^[A-Za-z]:$/.test(head) ? head + "\\" : head || "/";
};

const nameOf = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;

interface Options {
  setJob: (text: string) => void;
  /** 在狀態列顯示進度與「取消」按鈕執行一個背景作業；回傳作業編號給進度事件比對。 */
  runJob: <T>(label: string, work: (id: number) => Promise<T>) => Promise<T>;
  /** 複製或移動（沿用 F5／F6 的衝突詢問、進度與驗證）；取消或失敗時回傳 null。 */
  transferPaths: (kind: TransferKind, sources: string[], destination: string, focus: PaneHandle) => Promise<TransferOutcome | null>;
  refreshFolders: (folders: string[]) => Promise<void>;
}

type DeleteDialog =
  | { kind: "confirm"; paths: string[]; measure: Measure | null; source: PaneHandle }
  | { kind: "failure"; failure: DeleteFailure; remaining: string[]; deleted: number; skipped: number; source: PaneHandle }
  | null;

/**
 * 檔案操作：剪貼簿（Ctrl+C／X／V）、新增資料夾、清單上直接改名、永久刪除、資源回收筒，以及復原／重做。
 * 復原紀錄放在 Rust 端，這裡只保存按鈕要顯示的說明。
 */
export function useFileOps({ setJob, runJob, transferPaths, refreshFolders }: Options) {
  const [journal, setJournal] = useState<JournalState>({ undo: null, redo: null });
  const [cut, setCut] = useState<{ paths: string[]; keys: ReadonlySet<string> } | null>(null);
  const [dialog, setDialog] = useState<DeleteDialog>(null);

  const syncJournal = useCallback(() => {
    api.journalState().then(setJournal, () => {});
  }, []);

  // 回到視窗時看看剪貼簿是否已被其他程式換掉；換掉了就取消剪下項目的半透明標示。
  useEffect(() => {
    if (!cut) return;
    const check = () => {
      api.clipboardRead().then(
        (clip) => {
          const same = clip?.cut && clip.paths.length === cut.paths.length && clip.paths.every((p, i) => p === cut.paths[i]);
          if (!same) setCut(null);
        },
        () => {},
      );
    };
    window.addEventListener("focus", check);
    return () => window.removeEventListener("focus", check);
  }, [cut]);

  const putOnClipboard = async (source: PaneHandle, isCut: boolean) => {
    const paths = source.selectedPaths();
    if (paths.length === 0) {
      source.showStatus(`請先選取要${isCut ? "剪下" : "複製"}的項目`);
      return;
    }
    try {
      await api.clipboardWrite({ paths, cut: isCut });
      setCut(isCut ? { paths, keys: new Set(paths.map(markKey)) } : null);
      const what = paths.length === 1 ? `「${nameOf(paths[0])}」` : ` ${paths.length} 個項目`;
      setJob(`已${isCut ? "剪下" : "複製"}${what}，到目的地按 Ctrl+V 貼上`);
    } catch (e) {
      setJob(`無法放到剪貼簿：${(e as Error).message}`);
    }
  };

  const paste = async (target: PaneHandle) => {
    let clip;
    try {
      clip = await api.clipboardRead();
    } catch (e) {
      setJob(`無法讀取剪貼簿：${(e as Error).message}`);
      return;
    }
    if (!clip || clip.paths.length === 0) {
      target.showStatus("剪貼簿裡沒有檔案");
      return;
    }
    const destination = target.path();
    const kind: TransferKind = clip.cut ? "move" : "copy";
    if (clip.cut && clip.paths.every((p) => markKey(parentOf(p)) === markKey(destination))) {
      target.showStatus("剪下的項目已經在這個資料夾裡");
      return;
    }
    const outcome = await transferPaths(kind, clip.paths, destination, target);
    if (outcome && clip.cut && outcome.succeeded > 0) {
      // 和檔案總管一樣：剪下的檔案貼上後清空剪貼簿。
      await api.clipboardClearCut(clip.paths).catch(() => {});
      setCut(null);
    }
    await refreshFolders([destination, ...clip.paths.map(parentOf)]);
    syncJournal();
  };

  const newFolder = async (source: PaneHandle) => {
    const dir = source.path();
    try {
      const path = await api.createFolder(dir);
      source.selectOnNextLoad(path, true);
      await refreshFolders([dir]);
      setJob(`已新增「${nameOf(path)}」，輸入名稱後按 Enter`);
    } catch (e) {
      setJob((e as Error).message);
    }
    syncJournal();
  };

  /** 清單上直接改名；失敗時丟出錯誤，由窗格顯示並留在輸入框。 */
  const renameInline = async (source: PaneHandle, path: string, newName: string) => {
    const renamed = await api.renameItem(path, newName);
    source.selectOnNextLoad(renamed);
    await refreshFolders([parentOf(path)]);
    setJob(`已改名為「${newName}」（Ctrl+Z 可復原）`);
    syncJournal();
    return renamed;
  };

  const trash = async (source: PaneHandle) => {
    const paths = source.selectedPaths();
    if (paths.length === 0) {
      source.showStatus("請先選取要刪除的項目");
      return;
    }
    try {
      const out = await runJob("移到資源回收筒", (id) => api.deleteToTrash(id, paths));
      let summary = `已把 ${out.trashed.length} 個項目移到資源回收筒`;
      if (out.errors.length > 0) summary += `，有 ${out.errors.length} 個項目無法刪除（${out.errors[0]}）`;
      if (out.cancelled) summary += "，其餘已取消";
      setJob(summary);
    } catch (e) {
      setJob(`刪除失敗：${(e as Error).message}`);
    }
    await refreshFolders([...new Set(paths.map(parentOf))]);
    syncJournal();
  };

  const askPermanentDelete = (source: PaneHandle) => {
    const paths = source.selectedPaths();
    if (paths.length === 0) {
      source.showStatus("請先選取要永久刪除的項目");
      return;
    }
    setDialog({ kind: "confirm", paths, measure: null, source });
    api.measureItems(paths).then(
      (measure) => setDialog((d) => (d?.kind === "confirm" && d.paths === paths ? { ...d, measure } : d)),
      () => {},
    );
  };

  /** 永久刪除 `paths`；遇到刪不掉的檔案就停下來詢問。`deleted`、`skipped` 是先前幾輪的累計。 */
  const runPermanentDelete = async (paths: string[], source: PaneHandle, deleted: number, skipped: number) => {
    let out;
    try {
      out = await runJob("永久刪除", (id) => api.deletePermanently(id, paths));
    } catch (e) {
      setJob(`永久刪除失敗：${(e as Error).message}`);
      return;
    }
    const total = deleted + out.deleted;
    await refreshFolders([...new Set(paths.map(parentOf))]);
    if (out.failure) {
      setDialog({ kind: "failure", failure: out.failure, remaining: out.remaining, deleted: total, skipped, source });
      setJob(`無法刪除「${nameOf(out.failure.path)}」`);
      return;
    }
    let summary = `已永久刪除 ${total} 個項目`;
    if (skipped > 0) summary += `，略過 ${skipped} 個`;
    if (out.cancelled) summary += "，其餘已取消";
    setJob(summary);
    source.focus();
  };

  const closeDialog = (source: PaneHandle) => {
    setDialog(null);
    source.focus();
  };

  const showResult = (verb: string, result: { label: string | null; error: string | null; folders: string[]; state: JournalState }) => {
    setJournal(result.state);
    setJob(result.label ? `已${verb}：${result.label}` : (result.error ?? ""));
    return refreshFolders(result.folders);
  };

  const undo = async () => {
    try {
      await showResult("復原", await api.undo());
    } catch (e) {
      setJob(`復原失敗：${(e as Error).message}`);
    }
  };

  const redo = async () => {
    try {
      await showResult("重做", await api.redo());
    } catch (e) {
      setJob(`重做失敗：${(e as Error).message}`);
    }
  };

  let dialogs: ReactNode = null;
  if (dialog?.kind === "confirm") {
    const { paths, source } = dialog;
    dialogs = (
      <ConfirmPermanentDelete
        paths={paths}
        measure={dialog.measure}
        onCancel={() => closeDialog(source)}
        onConfirm={() => {
          closeDialog(source);
          void runPermanentDelete(paths, source, 0, 0);
        }}
      />
    );
  } else if (dialog?.kind === "failure") {
    const { failure, remaining, deleted, skipped, source } = dialog;
    const cancel = () => {
      closeDialog(source);
      setJob(`已永久刪除 ${deleted} 個項目${skipped > 0 ? `，略過 ${skipped} 個` : ""}，其餘已取消`);
    };
    dialogs = (
      <DeleteFailureDialog
        failure={failure}
        remaining={remaining.length}
        onRetry={() => {
          closeDialog(source);
          void runPermanentDelete([failure.item, ...remaining], source, deleted, skipped);
        }}
        onSkip={() => {
          if (remaining.length === 0) {
            closeDialog(source);
            setJob(`已永久刪除 ${deleted} 個項目，略過 ${skipped + 1} 個`);
            return;
          }
          closeDialog(source);
          void runPermanentDelete(remaining, source, deleted, skipped + 1);
        }}
        onCancel={cancel}
      />
    );
  }

  return {
    journal,
    syncJournal,
    cutKeys: cut?.keys,
    copyToClipboard: (source: PaneHandle) => void putOnClipboard(source, false),
    cutToClipboard: (source: PaneHandle) => void putOnClipboard(source, true),
    paste: (target: PaneHandle) => void paste(target),
    newFolder: (source: PaneHandle) => void newFolder(source),
    renameInline,
    trash: (source: PaneHandle) => void trash(source),
    askPermanentDelete,
    undo: () => void undo(),
    redo: () => void redo(),
    dialogs,
  };
}
