import { useCallback, useEffect, useState } from "react";
import type { Side } from "../api";
import { joinRelative, pathsToSelect } from "../lib/compare";
import { loadFlag, saveFlag } from "../lib/prefs";
import type { PaneHandle } from "./Pane";
import { useCompare } from "./useCompare";
import { useSyncBrowse } from "./useSyncBrowse";

interface TabLike {
  id: number;
  left: string;
  right: string;
  active: Side;
}

const other = (side: Side): Side => (side === "left" ? "right" : "left");

/**
 * 雙窗格進階工具的接線：資料夾比對、同步瀏覽、複製後驗證。
 * App 只需要把 paneProps 傳給窗格、在路徑變動時呼叫 onPathChange。
 */
export function useDualPaneTools(
  tab: TabLike | undefined,
  pane: (tabId: number, side: Side) => PaneHandle | undefined,
  report: (text: string) => void,
) {
  const compare = useCompare();
  const sync = useSyncBrowse();
  const [verifyCopies, setVerify] = useState(() => loadFlag("verifyCopies", false));

  const setVerifyCopies = useCallback((on: boolean) => {
    saveFlag("verifyCopies", on);
    setVerify(on);
  }, []);

  const session = compare.session;
  const comparing = !!tab && session?.tabId === tab.id;

  // 換到別的分頁或比對中的分頁被關掉時結束比對。
  const { stop } = compare;
  useEffect(() => {
    if (session && tab && session.tabId !== tab.id) stop();
  }, [session, tab, stop]);

  const toggleCompare = useCallback(() => {
    if (!tab) return;
    if (comparing) return compare.stop();
    const left = pane(tab.id, "left");
    const right = pane(tab.id, "right");
    if (left && right) compare.start(tab.id, left.path(), right.path());
  }, [tab, comparing, compare, pane]);

  const rerun = useCallback(() => {
    if (!session) return;
    const left = pane(session.tabId, "left");
    const right = pane(session.tabId, "right");
    if (left && right) compare.start(session.tabId, left.path(), right.path());
  }, [session, compare, pane]);

  const selectDifferences = useCallback(() => {
    if (!session?.report || !tab) return;
    const counts = { left: 0, right: 0 };
    for (const side of ["left", "right"] as Side[]) {
      const paths = pathsToSelect(session.report, side);
      counts[side] = paths.length;
      pane(session.tabId, side)?.selectPaths(paths);
    }
    pane(session.tabId, tab.active)?.focus();
    report(`已選取左側 ${counts.left} 個、右側 ${counts.right} 個項目，按 F5 複製到另一側（「不同」的項目會詢問是否覆蓋）`);
  }, [session, tab, pane, report]);

  /** 兩側一起進入比對結果中的子資料夾，然後重新比對。 */
  const openFolder = useCallback(
    async (relative: string) => {
      if (!session || !tab) return;
      const left = pane(session.tabId, "left");
      const right = pane(session.tabId, "right");
      if (!left || !right) return;
      const targets = { left: joinRelative(session.left, relative), right: joinRelative(session.right, relative) };
      if (sync.on) {
        // 同步瀏覽會帶動另一側，比對也會自動重新執行。
        await pane(session.tabId, tab.active)?.navigate(targets[tab.active]);
        return;
      }
      const [okLeft, okRight] = await Promise.all([left.navigate(targets.left), right.navigate(targets.right)]);
      if (okLeft && okRight) compare.start(session.tabId, targets.left, targets.right);
    },
    [session, tab, pane, sync.on, compare],
  );

  /** 窗格讀取了資料夾：先處理同步瀏覽，再讓比對決定要重新比對或結束。 */
  const onPathChange = useCallback(
    (t: TabLike, side: Side, path: string) => {
      sync.follow(`${t.id}:${side}`, t[side], path, t.active === side, pane(t.id, other(side)));
      compare.notifyPathChange(t.id, side, path, sync.on);
    },
    [sync, compare, pane],
  );

  const paneProps = (t: TabLike, side: Side) => ({
    compareMarks: compare.marksFor(t.id, side),
    hideSame: compare.diffOnlyFor(t.id),
  });

  return {
    compare,
    sync,
    comparing,
    verifyCopies,
    setVerifyCopies,
    toggleCompare,
    rerun,
    selectDifferences,
    openFolder,
    onPathChange,
    paneProps,
  };
}
