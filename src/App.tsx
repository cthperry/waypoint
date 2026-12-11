import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  api,
  type Drive,
  type Place,
  defaultSort,
  type ConflictPolicy,
  type RenameRules,
  type SessionSnapshot,
  type Side,
  type SortSpec,
  type TransferKind,
  type TransferOutcome,
} from "./api";
import { CompareBar } from "./components/CompareBar";
import { ConflictDialog } from "./components/ConflictDialog";
import { HashDialog } from "./components/HashDialog";
import { FOLDER_DRAG_TYPE, Pane, type PaneCommand, type PaneHandle } from "./components/Pane";
import { PreviewPanel } from "./components/PreviewPanel";
import { extractToOther } from "./components/archiveActions";
import { RenameDialog } from "./components/RenameDialog";
import { ToolsStatus } from "./components/ToolsStatus";
import { useDualPaneTools } from "./components/useDualPaneTools";
import { useFileOps } from "./components/useFileOps";
import { SearchPanel } from "./components/SearchPanel";
import { samePath } from "./lib/navigator";
import { buildCommands, type AppCommand, type CommandContext } from "./appCommands";
import { CommandPalette } from "./components/CommandPalette";
import type { MenuItem } from "./components/ContextMenu";
import { Sidebar } from "./components/Sidebar";
import { findByKey, pushRecent, shortcutLabel } from "./lib/commands";
import {
  addFavorite,
  defaultFavoriteName,
  indexOfFavorite,
  moveFavorite,
  pushClosed,
  removeFavorite,
  renameFavorite,
  undoRemoval,
  type Favorite,
  type Removal,
} from "./lib/favorites";

interface Tab {
  id: number;
  left: string;
  right: string;
  active: Side;
  /** 各窗格是否顯示隱藏項目（Ctrl+H）。 */
  leftHidden: boolean;
  rightHidden: boolean;
  leftSort: SortSpec;
  rightSort: SortSpec;
}

type TabState = Omit<Tab, "id">;

let nextId = 1;
const newTab = (
  left: string,
  right: string,
  active: Side = "left",
  leftHidden = false,
  rightHidden = false,
  leftSort: SortSpec = defaultSort,
  rightSort: SortSpec = defaultSort,
): Tab => ({ id: nextId++, left, right, active, leftHidden, rightHidden, leftSort, rightSort });
const hiddenKey = (side: Side) => (side === "left" ? "leftHidden" : "rightHidden");

/** 最近關閉的分頁（Ctrl+Shift+T），記住原本的位置。 */
interface ClosedTab {
  tab: TabState;
  index: number;
}

const DEFAULT_SIDEBAR = { collapsed: false, width: 200 };
const RECENT_KEY = "perry.palette.recent";

function loadRecent(): string[] {
  try {
    const list = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(list) ? list.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}
const other = (side: Side): Side => (side === "left" ? "right" : "left");

function folderName(path: string) {
  const trimmed = path.replace(/[\\/]+$/, "");
  const name = trimmed.split(/[\\/]/).pop();
  return name || path;
}

type Modal =
  | { kind: "conflict"; conflicts: number; destination: string; resolve: (p: ConflictPolicy | null) => void }
  | { kind: "rename"; sources: string[]; scope: string; source: PaneHandle; target: PaneHandle }
  | { kind: "hash"; paths: string[]; source: PaneHandle }
  | null;

export function App() {
  const [tabs, setTabs] = useState<Tab[] | null>(null);
  const [selected, setSelected] = useState(0);
  const [job, setJob] = useState<string>("就緒");
  const [busy, setBusy] = useState(false);
  const [modal, setModal] = useState<Modal>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const panes = useRef(new Map<string, PaneHandle>());
  const transferSeq = useRef(0);
  const activeTransfer = useRef<{ id: number; label: string } | null>(null);
  const defaults = useRef({ home: "C:\\", downloads: "C:\\" });
  // 側邊預覽窗格（Ctrl+P）：記住每個窗格游標所在的項目，顯示作用中窗格的那一個。
  const [previewPanel, setPreviewPanel] = useState(false);
  const [panelPath, setPanelPath] = useState<string | null>(null);
  const cursors = useRef(new Map<string, string | null>());
  // 側邊欄與我的最愛（存在工作階段裡）
  const [favorites, setFavorites] = useState<Favorite[]>([]);
  const [sidebar, setSidebar] = useState(DEFAULT_SIDEBAR);
  const [removal, setRemoval] = useState<Removal | null>(null);
  const [places, setPlaces] = useState<Place[]>([]);
  const [drives, setDrives] = useState<Drive[]>([]);
  // Ctrl+Shift+T：最近關閉的分頁
  const [closedTabs, setClosedTabs] = useState<ClosedTab[]>([]);
  // 命令面板：開啟時記住對哪個窗格執行
  const [palette, setPalette] = useState<{ ctx: CommandContext; query: string } | null>(null);
  const [recent, setRecent] = useState<string[]>(loadRecent);

  // 啟動：還原上次的分頁，沒有就開一個家目錄 + 下載的分頁。
  useEffect(() => {
    (async () => {
      try {
        defaults.current = await api.defaultPaths();
      } catch {
        /* 用預設值 */
      }
      let session: SessionSnapshot | null = null;
      try {
        session = await api.loadSession();
      } catch {
        session = null;
      }
      if (session && session.tabs.length > 0) {
        setTabs(session.tabs.map((t) => newTab(t.left, t.right, t.active, !!t.leftHidden, !!t.rightHidden, t.leftSort ?? defaultSort, t.rightSort ?? defaultSort)));
        setSelected(session.selected);
      } else {
        setTabs([newTab(defaults.current.home, defaults.current.downloads)]);
      }
      if (session?.favorites) setFavorites(session.favorites);
      if (session?.sidebar) setSidebar({ ...DEFAULT_SIDEBAR, ...session.sidebar });
    })();
    api.userPlaces().then(setPlaces, () => {});
  }, []);

  // 磁碟清單（側邊欄與命令面板用）：啟動時讀一次，視窗重新取得焦點時更新（可能插拔了隨身碟）。
  useEffect(() => {
    const load = () => void api.listDrives().then(setDrives, () => {});
    load();
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, []);

  // 分頁或路徑有變就存起來（延遲一下合併連續的變動）。
  useEffect(() => {
    if (!tabs) return;
    const timer = setTimeout(() => {
      api
        .saveSession({
          tabs: tabs.map(({ left, right, active, leftHidden, rightHidden, leftSort, rightSort }) => ({ left, right, active, leftHidden, rightHidden, leftSort, rightSort })),
          selected,
          favorites,
          sidebar,
        })
        .catch(() => {});
    }, 400);
    return () => clearTimeout(timer);
  }, [tabs, selected, favorites, sidebar]);

  useEffect(() => {
    const unlisten = api.onTransferProgress((id, p) => {
      const current = activeTransfer.current;
      if (!current || current.id !== id || !p.current) return;
      setJob(`${current.label}（${p.done + 1}/${p.total}）：${p.current}`);
    });
    return () => {
      void unlisten.then((f) => f());
    };
  }, []);

  const tab = tabs?.[selected];
  const paneKey = (t: Tab, side: Side) => `${t.id}:${side}`;
  const pane = (t: Tab, side: Side) => panes.current.get(paneKey(t, side));
  const paneById = useCallback((id: number, side: Side) => panes.current.get(`${id}:${side}`), []);
  const tools = useDualPaneTools(tab, paneById, setJob);

  useEffect(() => {
    if (previewPanel && tab) setPanelPath(cursors.current.get(paneKey(tab, tab.active)) ?? null);
  }, [previewPanel, tab?.id, tab?.active]); // eslint-disable-line react-hooks/exhaustive-deps

  const onCursorChange = (t: Tab, side: Side, path: string | null) => {
    cursors.current.set(paneKey(t, side), path);
    if (previewPanel && t.id === tab?.id && t.active === side) setPanelPath(path);
  };

  const updateTab = useCallback((id: number, patch: Partial<Tab>) => {
    setTabs((ts) => ts?.map((t) => (t.id === id ? { ...t, ...patch } : t)) ?? ts);
  }, []);

  // 不在 setTabs 的更新函式裡呼叫 setSelected：開發模式（StrictMode）會把更新函式執行兩次，
  // 關閉目前分頁之前的分頁時選取位置會被減兩次。
  const addTab = useCallback(() => {
    if (!tabs) return;
    const base = tabs[selected];
    const created = base
      ? newTab(base.left, base.right, base.active, base.leftHidden, base.rightHidden, base.leftSort, base.rightSort)
      : newTab(defaults.current.home, defaults.current.downloads);
    setTabs([...tabs, created]);
    setSelected(tabs.length);
  }, [tabs, selected]);

  const closeTab = useCallback(
    (index: number) => {
      if (!tabs || tabs.length <= 1) return;
      const { id: _id, ...closed } = tabs[index];
      setClosedTabs((stack) => pushClosed(stack, { tab: closed, index }));
      const next = tabs.filter((_, i) => i !== index);
      setTabs(next);
      setSelected(index < selected || selected >= next.length ? Math.max(0, selected - 1) : selected);
    },
    [tabs, selected],
  );

  /** Ctrl+Shift+T：在原本的位置重新開啟最近關閉的分頁（兩側路徑與隱藏項目設定都還原）。 */
  const reopenTab = useCallback(() => {
    const last = closedTabs.at(-1);
    if (!tabs || !last) return;
    const { left, right, active, leftHidden, rightHidden, leftSort, rightSort } = last.tab;
    const at = Math.min(last.index, tabs.length);
    setClosedTabs(closedTabs.slice(0, -1));
    setTabs([...tabs.slice(0, at), newTab(left, right, active, leftHidden, rightHidden, leftSort, rightSort), ...tabs.slice(at)]);
    setSelected(at);
  }, [tabs, closedTabs]);

  /** 重新整理所有正在顯示這些資料夾的窗格（含其他分頁）。 */
  const refreshFolders = useCallback(
    async (folders: string[]) => {
      if (!tabs) return;
      const jobs: Promise<void>[] = [];
      for (const t of tabs) {
        for (const side of ["left", "right"] as Side[]) {
          const handle = pane(t, side);
          if (handle && folders.some((f) => samePath(f, handle.path()))) jobs.push(handle.refresh());
        }
      }
      await Promise.all(jobs);
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tabs],
  );

  const askConflict = (conflicts: number, destination: string) =>
    new Promise<ConflictPolicy | null>((resolve) =>
      setModal({
        kind: "conflict",
        conflicts,
        destination,
        resolve: (p) => {
          setModal(null);
          resolve(p);
        },
      }),
    );

  /** 在狀態列顯示進度與「取消」按鈕執行一個背景作業（複製、移動、刪除共用）。 */
  const runJob = async <T,>(label: string, work: (id: number) => Promise<T>): Promise<T> => {
    const id = ++transferSeq.current;
    activeTransfer.current = { id, label };
    setBusy(true);
    setJob(`${label}中…`);
    try {
      return await work(id);
    } finally {
      activeTransfer.current = null;
      setBusy(false);
    }
  };

  /** 複製或移動：同名時詢問、顯示進度與結果。取消或失敗時回傳 null。 */
  const transferPaths = async (
    kind: TransferKind,
    sources: string[],
    destination: string,
    focus: PaneHandle,
  ): Promise<TransferOutcome | null> => {
    const label = kind === "copy" ? "複製" : "移動";
    let policy: ConflictPolicy = "keepBoth";
    const verify = kind === "copy" && tools.verifyCopies;
    try {
      const conflicts = await api.countConflicts({ kind, sources, destination, policy });
      if (conflicts > 0) {
        const chosen = await askConflict(conflicts, folderName(destination));
        // 對話框關閉後焦點回到清單，鍵盤才能繼續操作。
        focus.focus();
        if (!chosen) return null;
        policy = chosen;
      }
    } catch (e) {
      setJob(`無法${label}：${(e as Error).message}`);
      return null;
    }

    try {
      const result = await runJob(label, (id) => api.runTransfer(id, { kind, sources, destination, policy, verify }));
      let summary = `已${label}：成功 ${result.succeeded}`;
      if (verify && result.verified) summary += `（已驗證 ${result.verified}）`;
      if (result.skipped > 0) summary += `，略過 ${result.skipped}`;
      if (result.errors.length > 0) summary += `，失敗 ${result.errors.length}（${result.errors[0]}）`;
      if (result.cancelled) summary += "，其餘已取消";
      setJob(summary);
      return result;
    } catch (e) {
      setJob(`${label}失敗：${(e as Error).message}`);
      return null;
    } finally {
      ops.syncJournal();
    }
  };

  const transfer = async (kind: TransferKind, source: PaneHandle, target: PaneHandle) => {
    const sources = source.selectedPaths();
    if (sources.length === 0) {
      source.showStatus(`請先選取要${kind === "copy" ? "複製" : "移動"}的項目`);
      return;
    }
    const destination = target.path();
    if (kind === "move" && samePath(source.path(), destination)) {
      source.showStatus("兩側是同一個資料夾，不需要移動");
      return;
    }
    await transferPaths(kind, sources, destination, source);
    await Promise.all([source.refresh(), target.refresh()]);
  };

  const ops = useFileOps({ setJob, runJob, transferPaths, refreshFolders });

  const openRename = (source: PaneHandle, target: PaneHandle) => {
    const chosen = source.selectedPaths();
    const sources = chosen.length > 0 ? chosen : source.visiblePaths();
    if (sources.length === 0) {
      source.showStatus("這個資料夾沒有可以改名的項目");
      return;
    }
    const scope =
      chosen.length > 0 ? `套用到已選取的 ${sources.length} 個項目` : `未選取項目，將套用到目前清單中的全部 ${sources.length} 個項目`;
    setModal({ kind: "rename", sources, scope, source, target });
  };

  const applyRename = async (rules: RenameRules) => {
    if (modal?.kind !== "rename") return;
    const { sources, source, target } = modal;
    setModal(null);
    try {
      const done = await api.applyRename(sources, rules);
      setJob(`已改名 ${done.applied.length} 個項目（Ctrl+Z 可復原）`);
    } catch (e) {
      setJob(`改名失敗，已全部還原：${(e as Error).message}`);
    }
    ops.syncJournal();
    await Promise.all([source.refresh(), target.refresh()]);
    source.focus();
  };

  const onCommand = (t: Tab, side: Side, command: PaneCommand) => {
    const source = pane(t, side);
    const target = pane(t, other(side));
    if (!source || !target) return;
    if (busy && (command === "copy" || command === "move")) {
      source.showStatus("上一個作業還在進行，完成後會依序執行");
    }
    switch (command) {
      case "copy":
        return void transfer("copy", source, target);
      case "move":
        return void transfer("move", source, target);
      case "delete":
        return ops.trash(source);
      case "deletePermanently":
        return ops.askPermanentDelete(source);
      case "rename":
        return openRename(source, target);
      case "undo":
        return ops.undo();
      case "redo":
        return ops.redo();
      case "clipCopy":
        return ops.copyToClipboard(source);
      case "clipCut":
        return ops.cutToClipboard(source);
      case "paste":
        return ops.paste(source);
      case "newFolder":
        return ops.newFolder(source);
      case "extract":
        return void extractToOther(source, target, setJob);
      case "hash": {
        const paths = source.selectedPaths();
        if (paths.length > 0) setModal({ kind: "hash", paths, source });
        return;
      }
    }
  };

  // ---- 指令登錄表 ----
  const ctxFor = (t: Tab, side: Side): CommandContext => ({ tabId: t.id, side, source: pane(t, side), target: pane(t, other(side)) });
  const activeCtx = (): CommandContext | null => (tab ? ctxFor(tab, tab.active) : null);
  const focusActive = () => {
    if (tab) pane(tab, tab.active)?.focus();
  };

  const navigateTo = (ctx: CommandContext, path: string) => {
    const target = ctx.source;
    if (!target) return;
    void target.navigate(path).then(() => target.focus());
  };

  /** 加入我的最愛：選取中的資料夾；沒有選取資料夾時加入目前的資料夾。 */
  const addFavorites = (paths: string[], at?: number) => {
    let next = favorites;
    const added: string[] = [];
    let index = at ?? favorites.length;
    for (const path of paths) {
      if (indexOfFavorite(next, path) >= 0) continue;
      next = addFavorite(next, path, index++);
      added.push(defaultFavoriteName(path));
    }
    setFavorites(next);
    if (added.length === 0) setJob(paths.length > 1 ? "這些資料夾都已在我的最愛中" : `「${defaultFavoriteName(paths[0] ?? "")}」已在我的最愛中`);
    else setJob(`已加入我的最愛：${added.join("、")}`);
  };

  const removeFav = (index: number) => {
    const result = removeFavorite(favorites, index);
    if (!result) return;
    setFavorites(result.list);
    setRemoval(result);
    setJob(`已從我的最愛移除「${result.removed.name}」`);
  };

  const undoRemoveFav = () => {
    if (!removal) return;
    setFavorites(undoRemoval(favorites, removal));
    setJob(`已復原「${removal.removed.name}」`);
    setRemoval(null);
    focusActive();
  };

  const toggleSidebar = () => setSidebar((s) => ({ ...s, collapsed: !s.collapsed }));

  const commands: AppCommand[] = buildCommands({
    tabCount: tabs?.length ?? 0,
    closedCount: closedTabs.length,
    addTab,
    closeSelectedTab: () => closeTab(selected),
    cycleTab: (delta) => tabs && setSelected((s) => (s + delta + tabs.length) % tabs.length),
    selectTab: (index) => tabs && index < tabs.length && setSelected(index),
    reopenTab,
    switchPane: (ctx) => {
      updateTab(ctx.tabId, { active: other(ctx.side) });
      ctx.target?.focus();
    },
    toggleHidden: (ctx) => {
      const t = tabs?.find((x) => x.id === ctx.tabId);
      if (t) updateTab(t.id, { [hiddenKey(ctx.side)]: !t[hiddenKey(ctx.side)] } as Partial<Tab>);
    },
    openSearch: () => setSearchOpen(true),
    comparing: tools.comparing,
    toggleCompare: tools.toggleCompare,
    syncOn: tools.sync.on,
    toggleSync: tools.sync.toggle,
    verifyCopies: tools.verifyCopies,
    setVerifyCopies: tools.setVerifyCopies,
    previewPanel,
    togglePreviewPanel: () => setPreviewPanel((v) => !v),
    sidebarCollapsed: sidebar.collapsed,
    toggleSidebar,
    openPalette: () => {
      const ctx = activeCtx();
      if (ctx) setPalette({ ctx, query: "" });
    },
    addFavorites: (ctx) => {
      const source = ctx.source;
      if (!source) return;
      const folders = source.info().selectedFolders;
      addFavorites(folders.length > 0 ? folders : [source.path()]);
    },
    favorites,
    places,
    drives,
    navigate: navigateTo,
  });
  const commandsRef = useRef(commands);
  commandsRef.current = commands;

  /** 檔案清單上的按鍵：所有指令都可以（對這個窗格執行）。 */
  const paneShortcut = (t: Tab, side: Side) => (e: React.KeyboardEvent) => {
    const ctx = ctxFor(t, side);
    const command = findByKey(commandsRef.current, e);
    if (!command) return false;
    command.run(ctx);
    return true;
  };

  /** 右鍵選單項目：名稱、快捷鍵、能不能用都來自指令登錄表。 */
  const menuCommand = (t: Tab, side: Side) => (id: string, hideWhenDisabled?: boolean): MenuItem | null => {
    const command = commandsRef.current.find((c) => c.id === id);
    if (!command) return null;
    const ctx = ctxFor(t, side);
    const enabled = command.enabled?.(ctx) ?? true;
    if (!enabled && hideWhenDisabled) return null;
    return { label: command.title, shortcut: shortcutLabel(command), disabled: !enabled, action: () => command.run(ctx) };
  };

  const runFromPalette = (command: AppCommand) => {
    if (!palette) return;
    const { ctx } = palette;
    setPalette(null);
    const next = pushRecent(recent, command.id);
    setRecent(next);
    try {
      localStorage.setItem(RECENT_KEY, JSON.stringify(next));
    } catch {
      /* 存不了就算了 */
    }
    // 先把焦點還給清單，指令若要開對話框或輸入框會再把焦點移過去
    ctx.source?.focus();
    command.run(ctx);
  };

  // 全域快捷鍵：焦點不在檔案清單時（例如搜尋框、側邊欄）只處理分頁、搜尋等全域指令，
  // 並擋掉瀏覽器預設的重新整理、尋找、書籤、歷程記錄等行為。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const key = e.key.toLowerCase();
      const ctx = activeCtxRef.current();
      const command = ctx ? findByKey(commandsRef.current, e, true) : undefined;
      if (command && ctx) {
        e.preventDefault();
        command.run(ctx);
      } else if (
        e.key === "F5" ||
        e.key === "F3" ||
        e.key === "F7" ||
        (e.ctrlKey && ["r", "f", "p", "g", "j", "u", "d", "h", "b", "w"].includes(key))
      ) {
        e.preventDefault();
      }
    };
    const noMenu = (e: MouseEvent) => e.preventDefault();
    window.addEventListener("keydown", onKey);
    window.addEventListener("contextmenu", noMenu);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("contextmenu", noMenu);
    };
  }, []);
  const activeCtxRef = useRef(activeCtx);
  activeCtxRef.current = activeCtx;

  const titles = useMemo(() => tabs?.map((t) => folderName(t.active === "left" ? t.left : t.right)) ?? [], [tabs]);

  if (!tabs || !tab) return <div className="loading">載入中…</div>;

  return (
    <div className="app">
      <header className="tabbar" role="tablist">
        <button
          className={`sidebar-toggle${sidebar.collapsed ? "" : " on"}`}
          title={sidebar.collapsed ? "顯示側邊欄（Ctrl+B）" : "隱藏側邊欄（Ctrl+B）"}
          aria-pressed={!sidebar.collapsed}
          onMouseDown={(e) => e.preventDefault()}
          onClick={toggleSidebar}
        >
          ☰
        </button>
        {tabs.map((t, i) => (
          <div
            key={t.id}
            role="tab"
            aria-selected={i === selected}
            className={`tab${i === selected ? " selected" : ""}`}
            title={`${t.active === "left" ? t.left : t.right}${i < 9 ? `（Ctrl+${i + 1}）` : ""}`}
            draggable
            onDragStart={(e) => {
              // 把分頁拖到側邊欄：加入作用中窗格的資料夾
              const path = t.active === "left" ? t.left : t.right;
              e.dataTransfer.setData(FOLDER_DRAG_TYPE, JSON.stringify([path]));
              e.dataTransfer.setData("text/plain", path);
              e.dataTransfer.effectAllowed = "link";
            }}
            onMouseDown={(e) => {
              if (e.button === 1) {
                e.preventDefault();
                closeTab(i);
              } else setSelected(i);
            }}
          >
            <span className="tab-title">{titles[i]}</span>
            {tabs.length > 1 && (
              <button
                className="tab-close"
                title="關閉分頁（Ctrl+W）"
                onMouseDown={(e) => e.stopPropagation()}
                onClick={() => closeTab(i)}
              >
                ×
              </button>
            )}
          </div>
        ))}
        <button className="tab-add" title="新增分頁（Ctrl+T）" onClick={addTab}>
          +
        </button>
        <button className="search-open" title="搜尋整台電腦的檔名（Ctrl+E）" onClick={() => setSearchOpen(true)}>
          搜尋（Ctrl+E）
        </button>
      </header>

      <div className="body">
      {!sidebar.collapsed && (
        <Sidebar
          width={sidebar.width}
          favorites={favorites}
          drives={drives}
          places={places}
          currentPath={tab.active === "left" ? tab.left : tab.right}
          removed={removal?.removed ?? null}
          onNavigate={(path, otherPane) => {
            const ctx = ctxFor(tab, otherPane ? other(tab.active) : tab.active);
            if (otherPane) updateTab(tab.id, { active: ctx.side });
            navigateTo(ctx, path);
          }}
          onAddFolders={(paths, at) => addFavorites(paths, at)}
          onMove={(from, to) => setFavorites((list) => moveFavorite(list, from, to))}
          onRename={(index, name) => setFavorites((list) => renameFavorite(list, index, name))}
          onRemove={removeFav}
          onUndoRemove={undoRemoveFav}
          onDismissRemoved={() => setRemoval(null)}
          onResize={(width) => setSidebar((s) => ({ ...s, width }))}
          onCollapse={() => {
            setSidebar((s) => ({ ...s, collapsed: true }));
            focusActive();
          }}
          onFocusList={focusActive}
        />
      )}
      <main className={`workspace${previewPanel ? " with-preview" : ""}`}>
        {tabs.map((t, i) => (
          <div key={t.id} className="dual" style={{ display: i === selected ? "grid" : "none" }}>
            {(["left", "right"] as Side[]).map((side) => (
              <Pane
                key={side}
                ref={(h) => {
                  if (h) panes.current.set(paneKey(t, side), h);
                  else panes.current.delete(paneKey(t, side));
                }}
                initialPath={side === "left" ? t.left : t.right}
                active={t.active === side}
                visible={i === selected}
                onActivate={() => t.active !== side && updateTab(t.id, { active: side })}
                onPathChange={(path) => {
                  tools.onPathChange(t, side, path);
                  updateTab(t.id, { [side]: path } as Partial<Tab>);
                }}
                {...tools.paneProps(t, side)}
                onSwitchPane={() => {
                  updateTab(t.id, { active: other(side) });
                  pane(t, other(side))?.focus();
                }}
                onCommand={(command) => onCommand(t, side, command)}
                onCursorChange={(path) => onCursorChange(t, side, path)}
                showHidden={t[hiddenKey(side)]}
                onShortcut={paneShortcut(t, side)}
                menuCommand={menuCommand(t, side)}
                onOpenPalette={(query) => setPalette({ ctx: ctxFor(t, side), query })}
                cutKeys={ops.cutKeys}
                initialSort={side === "left" ? t.leftSort : t.rightSort}
                onSortChange={(sort) => updateTab(t.id, side === "left" ? { leftSort: sort } : { rightSort: sort })}
                onInlineRename={(path, name) => {
                  const handle = pane(t, side);
                  return handle ? ops.renameInline(handle, path, name) : Promise.reject(new Error("窗格已關閉"));
                }}
              />
            ))}
          </div>
        ))}
        {previewPanel && <PreviewPanel path={panelPath} onClose={() => setPreviewPanel(false)} />}
      </main>
      </div>

      <CompareBar
        compare={tools.compare}
        onSelectDifferences={tools.selectDifferences}
        onOpenFolder={(relative) => void tools.openFolder(relative)}
        onRerun={tools.rerun}
      />

      <footer className="statusbar">
        <span className="job" title={job}>
          {job}
        </span>
        {busy && (
          <button onClick={() => void api.cancelTransfers()} title="目前項目完成後停止">
            取消
          </button>
        )}
        {ops.journal.undo && (
          <button className="undo-button" onClick={() => (ops.undo(), pane(tab, tab.active)?.focus())} title={`復原：${ops.journal.undo}（Ctrl+Z）`}>
            復原
          </button>
        )}
        {ops.journal.redo && (
          <button className="redo-button" onClick={() => (ops.redo(), pane(tab, tab.active)?.focus())} title={`重做：${ops.journal.redo}（Ctrl+Y）`}>
            重做
          </button>
        )}
        <button onClick={() => setPreviewPanel((v) => !v)} title="顯示或隱藏預覽窗格（Ctrl+P）">
          {previewPanel ? "隱藏預覽" : "預覽窗格"}
        </button>
        <ToolsStatus
          comparing={tools.comparing}
          onToggleCompare={tools.toggleCompare}
          syncOn={tools.sync.on}
          onToggleSync={tools.sync.toggle}
          verifyCopies={tools.verifyCopies}
          onToggleVerify={tools.setVerifyCopies}
        />
        <span className="hints">Ctrl+Shift+P 指令・Ctrl+E 搜尋・Space 預覽・F5 複製・F6 移動・F2 改名・Del 刪除・Ctrl+Z 復原・Tab 切換窗格</span>
      </footer>

      <SearchPanel
        open={searchOpen}
        activeFolder={() => pane(tab, tab.active)?.path() ?? (tab.active === "left" ? tab.left : tab.right)}
        onReveal={(hit) => {
          setSearchOpen(false);
          const target = pane(tab, tab.active);
          if (target) void target.reveal(hit.folder, hit.path);
        }}
        onClose={() => {
          setSearchOpen(false);
          pane(tab, tab.active)?.focus();
        }}
      />

      {palette && (
        <CommandPalette
          commands={commands}
          ctx={palette.ctx}
          initialQuery={palette.query}
          recent={recent}
          onRun={runFromPalette}
          onClose={() => {
            setPalette(null);
            palette.ctx.source?.focus();
          }}
        />
      )}

      {modal?.kind === "conflict" && (
        <ConflictDialog conflicts={modal.conflicts} destinationName={modal.destination} onChoose={modal.resolve} />
      )}
      {modal?.kind === "rename" && (
        <RenameDialog
          sources={modal.sources}
          scopeText={modal.scope}
          onApply={(rules) => void applyRename(rules)}
          onCancel={() => {
            setModal(null);
            modal.source.focus();
          }}
        />
      )}
      {ops.dialogs}
      {modal?.kind === "hash" && (
        <HashDialog
          paths={modal.paths}
          onClose={() => {
            setModal(null);
            modal.source.focus();
          }}
        />
      )}
    </div>
  );
}
