import { useCallback, useRef, useState } from "react";
import { samePath } from "../lib/navigator";
import { loadFlag, saveFlag } from "../lib/prefs";
import { lastSegment, mirrorNavigation } from "../lib/syncNav";
import type { PaneHandle } from "./Pane";

export interface SyncBrowse {
  on: boolean;
  toggle: () => void;
  /**
   * 窗格換了資料夾。是使用者在作用中窗格的操作時，讓另一側走到對應的相對路徑；
   * 對應的資料夾不存在就在另一側顯示提示，另一側維持原處。
   * 回傳 true 表示另一側會跟著移動（比對模式可以據此重新比對而不是結束）。
   */
  follow: (key: string, from: string, to: string, isActive: boolean, other: PaneHandle | undefined) => boolean;
}

/** 同步瀏覽（Ctrl+Shift+S）：開關會記住。 */
export function useSyncBrowse(): SyncBrowse {
  const [on, setOn] = useState(() => loadFlag("syncBrowse", false));
  const onRef = useRef(on);
  onRef.current = on;
  /** 由同步瀏覽帶動的窗格（鍵：分頁:側），它自己的路徑變動不再往回帶動。 */
  const following = useRef(new Map<string, string>());

  const toggle = useCallback(() => {
    setOn((v) => {
      saveFlag("syncBrowse", !v);
      return !v;
    });
  }, []);

  const follow = useCallback((key: string, from: string, to: string, isActive: boolean, other: PaneHandle | undefined) => {
    const expected = following.current.get(key);
    if (expected !== undefined) {
      following.current.delete(key);
      if (samePath(expected, to)) return false;
    }
    if (!onRef.current || !isActive || !other || samePath(from, to)) return false;

    const target = mirrorNavigation(from, to, other.path());
    if (!target) {
      other.showStatus("同步瀏覽：這一側沒有對應的資料夾");
      return false;
    }
    if (samePath(target, other.path())) return true;
    const otherKey = key.replace(/:(left|right)$/, (_, side: string) => `:${side === "left" ? "right" : "left"}`);
    following.current.set(otherKey, target);
    void other.navigate(target).then((ok) => {
      if (!ok) {
        following.current.delete(otherKey);
        other.showStatus(`同步瀏覽：這一側沒有「${lastSegment(target)}」`);
      }
    });
    return true;
  }, []);

  return { on, toggle, follow };
}
