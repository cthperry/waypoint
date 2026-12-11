import { forwardRef, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
import { api, defaultSort, type FileEntry, type Listing, type SortColumn, type SortSpec } from "../api";
import { hiddenWhenDiffOnly, markKey, type RowMark } from "../lib/compare";
import { filterByName } from "../lib/filter";
import { formatDate, formatSize, typeLabel } from "../lib/format";
import { createNav, goBack, goForward, samePath, visit, type NavState } from "../lib/navigator";
import { isArchiveName } from "../lib/preview";
import { nextSort, sortEntries } from "../lib/sort";
import { previewApi } from "../previewApi";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { DriveMenu, driveName } from "./DriveMenu";
import { PreviewOverlay } from "./PreviewOverlay";

export type PaneCommand =
  | "copy"
  | "move"
  | "rename"
  | "delete"
  | "deletePermanently"
  | "undo"
  | "redo"
  | "extract"
  | "hash"
  | "clipCopy"
  | "clipCut"
  | "paste"
  | "newFolder";

/** 窗格內部的動作，由指令登錄表（命令面板、快捷鍵、右鍵選單）透過 PaneHandle.run 執行。 */
export type PaneAction =
  | "back"
  | "forward"
  | "up"
  | "refresh"
  | "selectAll"
  | "editPath"
  | "filter"
  | "copyPath"
  | "preview"
  | "drives"
  | "open"
  | "reveal"
  /** F2：只選一個項目時在清單上改名，否則開批次改名。 */
  | "rename";

/** 指令判斷能不能用時需要的窗格狀態。 */
export interface PaneInfo {
  canBack: boolean;
  canForward: boolean;
  canUp: boolean;
  /** 有選取項目。 */
  hasSelection: boolean;
  /** 選取的項目中有檔案（不是資料夾）。 */
  hasFileSelection: boolean;
  /** 游標或選取的第一個項目（開啟、預覽用）。 */
  hasCursor: boolean;
  /** 選取的第一個項目是可以解壓縮的壓縮檔。 */
  selectionIsArchive: boolean;
  inArchive: boolean;
  /** 選取的資料夾（加入我的最愛用）。 */
  selectedFolders: string[];
  /** 只選了一個項目（清單上改名用）。 */
  singleSelection: boolean;
}

export interface PaneHandle {
  path: () => string;
  selectedPaths: () => string[];
  visiblePaths: () => string[];
  refresh: () => Promise<void>;
  focus: () => void;
  showStatus: (text: string) => void;
  /** 前往資料夾（記入瀏覽紀錄）；失敗時保留原本內容並回傳 false。 */
  navigate: (path: string) => Promise<boolean>;
  /** 把選取改成這些路徑（只選目前清單中有的項目）。 */
  selectPaths: (paths: string[]) => void;
  /** 前往 `folder` 並選取其中的 `path`（搜尋結果用）。 */
  reveal: (folder: string, path: string) => Promise<boolean>;
  run: (action: PaneAction) => void;
  /** 送出檔案指令（壓縮檔內唯讀的檢查在這裡）。 */
  command: (command: PaneCommand) => void;
  info: () => PaneInfo;
  /** 下次讀取清單後選取 `path`；`rename` 為 true 時接著在清單上直接改名（新增資料夾用）。 */
  selectOnNextLoad: (path: string, rename?: boolean) => void;
}

interface Props {
  initialPath: string;
  active: boolean;
  visible: boolean;
  onActivate: () => void;
  onPathChange: (path: string) => void;
  onCommand: (command: PaneCommand) => void;
  onSwitchPane: () => void;
  /** 游標所在項目改變時通知（側邊預覽窗格用）。 */
  onCursorChange?: (path: string | null) => void;
  /** 資料夾比對時每一列的標示，鍵為 markKey(路徑)。 */
  compareMarks?: ReadonlyMap<string, RowMark> | null;
  /** 比對時只顯示差異（藏起相同的項目）。 */
  hideSame?: boolean;
  /** 顯示隱藏項目（Ctrl+H）。 */
  showHidden?: boolean;
  /** 清單上的按鍵先交給指令登錄表；有指令處理時回傳 true。 */
  onShortcut?: (e: React.KeyboardEvent) => boolean;
  /** 從指令登錄表取得右鍵選單項目（已綁定這個窗格）；hideWhenDisabled 時停用的項目不列出。 */
  menuCommand?: (id: string, hideWhenDisabled?: boolean) => MenuItem | null;
  /** 在路徑列輸入「>」時開啟命令面板。 */
  onOpenPalette?: (query: string) => void;
  /** 已剪下、等待貼上的項目（鍵為 markKey(路徑)），顯示成半透明。 */
  cutKeys?: ReadonlySet<string>;
  /** 起始的排序方式（工作階段還原）。 */
  initialSort?: SortSpec;
  onSortChange?: (sort: SortSpec) => void;
  /** 在清單上直接改名；成功回傳新路徑，失敗丟出錯誤（訊息會顯示在窗格狀態列）。 */
  onInlineRename?: (path: string, newName: string) => Promise<string>;
}

const COLUMNS: { column: SortColumn; label: string; className: string }[] = [
  { column: "name", label: "名稱", className: "col-name" },
  { column: "modified", label: "修改日期", className: "col-date" },
  { column: "type", label: "類型", className: "col-type" },
  { column: "size", label: "大小", className: "col-size" },
];

/** 改名時預先選取的範圍：檔案不含副檔名（和檔案總管相同）。 */
function stemLength(name: string, isDir: boolean) {
  const dot = name.lastIndexOf(".");
  return isDir || dot <= 0 ? name.length : dot;
}

/** 拖曳資料夾（到側邊欄的我的最愛）用的資料格式。 */
export const FOLDER_DRAG_TYPE = "application/x-perry-folders";

const ROW = 26;
const OVERSCAN = 8;

export const Pane = forwardRef<PaneHandle, Props>(function Pane(props, ref) {
  const {
    initialPath,
    active,
    visible,
    onActivate,
    onPathChange,
    onCommand: sendCommand,
    onSwitchPane,
    onCursorChange,
    compareMarks,
    hideSame,
    showHidden = false,
    onShortcut,
    menuCommand,
    onOpenPalette,
    cutKeys,
    initialSort,
    onSortChange,
    onInlineRename,
  } = props;
  const [nav, setNav] = useState<NavState>(() => createNav(initialPath));
  const [listing, setListing] = useState<Listing | null>(null);
  const [filter, setFilter] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [cursor, setCursor] = useState(0);
  const [anchor, setAnchor] = useState(0);
  const [status, setStatus] = useState<string | null>(null);
  const [editingPath, setEditingPath] = useState(false);
  const [pathText, setPathText] = useState(initialPath);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewHeight, setViewHeight] = useState(400);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [driveMenu, setDriveMenu] = useState<{ x: number; y: number } | null>(null);
  const driveButtonRef = useRef<HTMLButtonElement>(null);
  const [previewing, setPreviewing] = useState(false);
  const [sort, setSort] = useState<SortSpec>(initialSort ?? defaultSort);
  // 清單上直接改名：正在改的項目與輸入框內容。
  const [editing, setEditing] = useState<{ path: string; text: string } | null>(null);
  const editRef = useRef<HTMLInputElement>(null);
  const committing = useRef(false);
  // 結束改名時焦點回到清單會觸發輸入框的 blur；這時不要再送出一次。
  const skipBlur = useRef(false);

  const listRef = useRef<HTMLDivElement>(null);
  const pathRef = useRef<HTMLInputElement>(null);
  const filterRef = useRef<HTMLInputElement>(null);
  const typeAhead = useRef({ text: "", at: 0 });
  const loadSeq = useRef(0);
  const navRef = useRef(nav);
  navRef.current = nav;
  const pendingReveal = useRef<string | null>(null);
  const showHiddenRef = useRef(showHidden);
  showHiddenRef.current = showHidden;
  const pendingRename = useRef(false);
  const keepCursorOn = useRef<string | null>(null);

  // 排序只在清單或排序方式改變時重算；篩選另外處理，打字時不必重新排序。
  const sorted = useMemo(() => sortEntries(listing?.entries ?? [], sort), [listing, sort]);
  const entries = useMemo(() => {
    const matched = filterByName(sorted, filter);
    if (!hideSame || !compareMarks) return matched;
    return matched.filter((e) => !hiddenWhenDiffOnly(compareMarks.get(markKey(e.path))));
  }, [sorted, filter, hideSame, compareMarks]);
  const entriesRef = useRef(entries);
  entriesRef.current = entries;

  const showStatus = useCallback((text: string) => setStatus(text), []);

  // 壓縮檔內唯讀：移動、改名、刪除、剪貼簿直接擋下；複製（F5）會解壓縮到另一側。
  const inArchive = listing?.archive != null;
  const READ_ONLY: PaneCommand[] = ["move", "rename", "delete", "deletePermanently", "clipCopy", "clipCut", "paste", "newFolder"];
  const onCommand = (command: PaneCommand) => {
    if (inArchive && READ_ONLY.includes(command)) {
      setStatus("壓縮檔內為唯讀，只能用 F5 複製（解壓縮）到另一側");
      return;
    }
    sendCommand(command);
  };

  const cursorPath = entries[cursor]?.path ?? null;
  const cursorCallback = useRef(onCursorChange);
  cursorCallback.current = onCursorChange;
  useEffect(() => cursorCallback.current?.(cursorPath), [cursorPath]);

  /** 讀取資料夾；成功才更新畫面，失敗保留原本內容並顯示原因。 */
  const load = useCallback(
    async (path: string, apply: (listed: string) => NavState, keepSelection: boolean) => {
      const seq = ++loadSeq.current;
      try {
        const result = await api.listDir(path, showHiddenRef.current);
        if (seq !== loadSeq.current) return false;
        const next = apply(result.path);
        setNav(next);
        setListing(result);
        setPathText(result.path);
        setStatus(null);
        if (!keepSelection) {
          setSelected(new Set());
          setCursor(0);
          setAnchor(0);
          listRef.current?.scrollTo({ top: 0 });
          setFilter("");
        } else {
          const present = new Set(result.entries.map((e) => e.path));
          setSelected((s) => new Set([...s].filter((p) => present.has(p))));
          setCursor((c) => Math.min(c, Math.max(0, result.entries.length - 1)));
        }
        onPathChange(result.path);
        return true;
      } catch (e) {
        if (seq === loadSeq.current) setStatus(`無法開啟：${(e as Error).message}`);
        return false;
      }
    },
    [onPathChange],
  );

  const navigate = useCallback((path: string) => load(path, (p) => visit(navRef.current, p), false), [load]);
  const reveal = useCallback(
    async (folder: string, path: string) => {
      pendingReveal.current = path;
      const ok = await navigate(folder);
      if (!ok) pendingReveal.current = null;
      return ok;
    },
    [navigate],
  );

  // 搜尋結果跳過來、新增資料夾或改名後，等清單載入後選取目標並捲到畫面中間。
  useEffect(() => {
    const target = pendingReveal.current;
    if (!target || !listing) return;
    pendingReveal.current = null;
    const rename = pendingRename.current;
    pendingRename.current = false;
    const index = entries.findIndex((e) => samePath(e.path, target));
    if (index < 0 && filter) {
      // 新項目被篩選條件擋住時先清掉篩選，下一次重算後再選。
      pendingReveal.current = target;
      pendingRename.current = rename;
      setFilter("");
      return;
    }
    if (index < 0) {
      setStatus("找不到這個項目（可能是隱藏檔，或已被移動、刪除）");
      return;
    }
    setSelected(new Set([entries[index].path]));
    setCursor(index);
    setAnchor(index);
    const el = listRef.current;
    if (el) {
      el.scrollTop = Math.max(0, index * ROW - el.clientHeight / 2);
      el.focus();
    }
    if (rename) setEditing({ path: entries[index].path, text: entries[index].name });
  }, [listing, entries, filter]);

  // 換排序方式後游標留在原本的項目上。
  useEffect(() => {
    const keep = keepCursorOn.current;
    if (!keep) return;
    keepCursorOn.current = null;
    const index = entries.findIndex((e) => e.path === keep);
    if (index >= 0) {
      setCursor(index);
      setAnchor(index);
      ensureVisible(index);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [entries]);

  const changeSort = (column: SortColumn) => {
    keepCursorOn.current = entries[cursor]?.path ?? null;
    const next = nextSort(sort, column);
    setSort(next);
    onSortChange?.(next);
    listRef.current?.focus();
  };
  const refresh = useCallback(async () => {
    await load(navRef.current.path, (p) => ({ ...navRef.current, path: p }), true);
  }, [load]);

  /** 點工具列或麵包屑後把焦點還給清單，鍵盤才能繼續操作。 */
  const focusList = () => listRef.current?.focus();

  // 每個磁碟記住這個窗格最後停留的資料夾，切回該磁碟時回到那裡（同磁碟再選一次則回根目錄）。
  const lastByDrive = useRef(new Map<string, string>());
  useEffect(() => {
    const root = listing?.crumbs[0]?.path;
    if (root && listing && !listing.archive) lastByDrive.current.set(root.toLowerCase(), listing.path);
  }, [listing]);

  const openDriveMenu = () => {
    const r = driveButtonRef.current?.getBoundingClientRect();
    setDriveMenu(r ? { x: r.left, y: r.bottom + 2 } : { x: 40, y: 80 });
  };
  const closeDriveMenu = useCallback(() => {
    setDriveMenu(null);
    listRef.current?.focus();
  }, []);
  const pickDrive = useCallback(
    (root: string) => {
      setDriveMenu(null);
      const here = listing?.crumbs[0]?.path;
      const remembered = lastByDrive.current.get(root.toLowerCase());
      const target = here && here.toLowerCase() === root.toLowerCase() ? root : (remembered ?? root);
      void navigate(target).then(async (ok) => {
        // 記住的資料夾可能已經不在了，退回根目錄
        if (!ok && target !== root) await navigate(root);
        listRef.current?.focus();
      });
    },
    [navigate, listing],
  );

  const back = () => {
    const prev = goBack(nav);
    if (prev) void load(prev.path, (p) => ({ ...prev, path: p }), false);
  };
  const forward = () => {
    const next = goForward(nav);
    if (next) void load(next.path, (p) => ({ ...next, path: p }), false);
  };
  const up = () => {
    if (listing?.parent) void navigate(listing.parent);
  };

  // Ctrl+H 切換顯示隱藏項目時重新讀取，保留選取。
  const firstHidden = useRef(true);
  useEffect(() => {
    if (firstHidden.current) {
      firstHidden.current = false;
      return;
    }
    void refresh();
  }, [showHidden]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    void load(initialPath, (p) => createNav(p), false);
    // 只在第一次掛上時讀取起始資料夾。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setViewHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (active && visible) listRef.current?.focus();
  }, [active, visible]);

  // 選取改變時收起舊的提示（例如「請先選取要複製的項目」），改回顯示選取摘要。
  useEffect(() => setStatus(null), [selected]);

  const selectedPaths = useCallback(() => {
    const list = entriesRef.current;
    const chosen = list.filter((e) => selected.has(e.path)).map((e) => e.path);
    return chosen;
  }, [selected]);

  useImperativeHandle(
    ref,
    () => ({
      path: () => navRef.current.path,
      selectedPaths,
      visiblePaths: () => entriesRef.current.map((e) => e.path),
      refresh,
      focus: () => listRef.current?.focus(),
      showStatus,
      navigate,
      selectPaths: (paths: string[]) => {
        const wanted = new Set(paths.map(markKey));
        const list = entriesRef.current;
        const chosen = list.filter((e) => wanted.has(markKey(e.path)));
        setSelected(new Set(chosen.map((e) => e.path)));
        const first = chosen.length ? list.indexOf(chosen[0]) : -1;
        if (first >= 0) {
          setCursor(first);
          setAnchor(first);
          const el = listRef.current;
          if (el) el.scrollTop = Math.max(0, first * ROW - el.clientHeight / 2);
        }
      },
      reveal,
      run: (action: PaneAction) => actionsRef.current[action](),
      command: (command: PaneCommand) => commandRef.current(command),
      info: () => infoRef.current(),
      selectOnNextLoad: (path: string, rename = false) => {
        pendingReveal.current = path;
        pendingRename.current = rename;
      },
    }),
    [selectedPaths, refresh, showStatus, navigate, reveal],
  );

  const startRename = (entry: FileEntry | undefined) => {
    if (!entry) return;
    if (inArchive) {
      setStatus("壓縮檔內為唯讀，不能改名");
      return;
    }
    const index = entries.indexOf(entry);
    if (index >= 0) ensureVisible(index);
    setEditing({ path: entry.path, text: entry.name });
  };

  const finishEditing = () => {
    skipBlur.current = true;
    setEditing(null);
    listRef.current?.focus();
    skipBlur.current = false;
  };

  /** 確定改名：名稱沒變就結束；失敗時顯示原因並留在輸入框。 */
  const commitRename = async () => {
    if (!editing || committing.current) return;
    const entry = entries.find((e) => e.path === editing.path);
    if (!entry || editing.text === entry.name || !onInlineRename) return finishEditing();
    committing.current = true;
    try {
      await onInlineRename(entry.path, editing.text);
      finishEditing();
    } catch (e) {
      setStatus((e as Error).message);
      requestAnimationFrame(() => editRef.current?.focus());
    } finally {
      committing.current = false;
    }
  };

  const ensureVisible = (index: number) => {
    const el = listRef.current;
    if (!el) return;
    const top = index * ROW;
    if (top < el.scrollTop) el.scrollTop = top;
    else if (top + ROW > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW - el.clientHeight;
  };

  const moveCursor = (index: number, extend: boolean) => {
    if (entries.length === 0) return;
    const i = Math.max(0, Math.min(entries.length - 1, index));
    setCursor(i);
    if (extend) {
      const [a, b] = anchor <= i ? [anchor, i] : [i, anchor];
      setSelected(new Set(entries.slice(a, b + 1).map((e) => e.path)));
    } else {
      setAnchor(i);
      setSelected(new Set([entries[i].path]));
    }
    ensureVisible(i);
  };

  const open = (entry: FileEntry | undefined) => {
    if (!entry) return;
    if (entry.isDir || (!inArchive && isArchiveName(entry.name))) void navigate(entry.path);
    else if (inArchive)
      previewApi.openArchiveEntry(entry.path).catch((e) => setStatus(`無法開啟：${(e as Error).message}`));
    else api.openItem(entry.path).catch((e) => setStatus(`無法開啟：${(e as Error).message}`));
  };

  const clickRow = (index: number, e: React.MouseEvent) => {
    onActivate();
    const entry = entries[index];
    if (e.shiftKey) {
      const [a, b] = anchor <= index ? [anchor, index] : [index, anchor];
      setSelected(new Set(entries.slice(a, b + 1).map((x) => x.path)));
    } else if (e.ctrlKey) {
      setSelected((s) => {
        const next = new Set(s);
        if (next.has(entry.path)) next.delete(entry.path);
        else next.add(entry.path);
        return next;
      });
      setAnchor(index);
    } else {
      setSelected(new Set([entry.path]));
      setAnchor(index);
    }
    setCursor(index);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const page = Math.max(1, Math.floor(viewHeight / ROW) - 1);
    const key = e.key;
    const handled = () => {
      e.preventDefault();
      e.stopPropagation();
    };

    // 指令（F5、Delete、Ctrl+R、Alt+← 等）都在指令登錄表，這裡只處理游標移動與選取。
    if (onShortcut?.(e)) return handled();
    if (e.ctrlKey && key === " ") {
      handled();
      const entry = entries[cursor];
      if (!entry) return;
      setSelected((s) => {
        const next = new Set(s);
        if (next.has(entry.path)) next.delete(entry.path);
        else next.add(entry.path);
        return next;
      });
      return;
    }
    if (e.ctrlKey || e.altKey || e.metaKey) return;

    switch (key) {
      case "ArrowDown":
        return handled(), moveCursor(cursor + 1, e.shiftKey);
      case "ArrowUp":
        return handled(), moveCursor(cursor - 1, e.shiftKey);
      case "PageDown":
        return handled(), moveCursor(cursor + page, e.shiftKey);
      case "PageUp":
        return handled(), moveCursor(cursor - page, e.shiftKey);
      case "Home":
        return handled(), moveCursor(0, e.shiftKey);
      case "End":
        return handled(), moveCursor(entries.length - 1, e.shiftKey);
      case "Enter":
        return handled(), open(entries[cursor]);
      case "Tab":
        return handled(), onSwitchPane();
      case "Escape":
        handled();
        if (filter) setFilter("");
        else setSelected(new Set());
        return;
      case " ":
        handled();
        if (entries[cursor]) setPreviewing(true);
        return;
    }

    // 直接打字：跳到名稱開頭相符的項目。
    if (key.length === 1) {
      handled();
      const now = Date.now();
      const ta = typeAhead.current;
      ta.text = now - ta.at > 800 ? key.toLowerCase() : ta.text + key.toLowerCase();
      ta.at = now;
      const index = entries.findIndex((x) => x.name.toLowerCase().startsWith(ta.text));
      if (index >= 0) moveCursor(index, false);
    }
  };

  const startEditingPath = () => {
    setEditingPath(true);
    setPathText(nav.path);
    requestAnimationFrame(() => {
      pathRef.current?.focus();
      pathRef.current?.select();
    });
  };

  const submitPath = async () => {
    const ok = await navigate(pathText);
    if (ok) {
      setEditingPath(false);
      listRef.current?.focus();
    }
  };

  const copyPaths = async () => {
    const paths = selectedPaths();
    const text = (paths.length ? paths : [nav.path]).join("\r\n");
    try {
      await navigator.clipboard.writeText(text);
      setStatus(paths.length > 1 ? `已複製 ${paths.length} 個路徑` : "已複製路徑");
    } catch {
      setStatus("無法寫入剪貼簿");
    }
  };

  const onContextMenu = (e: React.MouseEvent, index: number | null) => {
    e.preventDefault();
    onActivate();
    if (index != null && !selected.has(entries[index].path)) {
      setSelected(new Set([entries[index].path]));
      setCursor(index);
      setAnchor(index);
    }
    setMenu({ x: e.clientX, y: e.clientY });
  };

  const hasSelection = selected.size > 0;
  const firstSelected = entries.find((x) => selected.has(x.path));
  const selectionIsArchive = !inArchive && !!firstSelected && !firstSelected.isDir && isArchiveName(firstSelected.name);

  // 指令登錄表透過 PaneHandle.run／info 使用的動作與狀態，每次重新繪製時更新。
  const actionsRef = useRef<Record<PaneAction, () => void>>(null!);
  actionsRef.current = {
    back,
    forward,
    up,
    refresh: () => void refresh(),
    selectAll: () => setSelected(new Set(entries.map((x) => x.path))),
    editPath: startEditingPath,
    filter: () => filterRef.current?.focus(),
    copyPath: () => void copyPaths(),
    preview: () => entries[cursor] && setPreviewing(true),
    drives: openDriveMenu,
    open: () => open(firstSelected ?? entries[cursor]),
    rename: () => (selected.size === 1 ? startRename(firstSelected) : onCommand("rename")),
    reveal: () =>
      void api.revealItem(firstSelected?.path ?? nav.path).catch((e) => setStatus(`無法開啟：${(e as Error).message}`)),
  };
  const commandRef = useRef(onCommand);
  commandRef.current = onCommand;
  const infoRef = useRef<() => PaneInfo>(null!);
  infoRef.current = () => ({
    canBack: nav.back.length > 0,
    canForward: nav.forward.length > 0,
    canUp: !!listing?.parent,
    hasSelection,
    hasFileSelection: entries.some((x) => selected.has(x.path) && !x.isDir),
    hasCursor: !!(firstSelected ?? entries[cursor]),
    selectionIsArchive,
    inArchive,
    selectedFolders: entries.filter((x) => selected.has(x.path) && x.isDir).map((x) => x.path),
    singleSelection: selected.size === 1,
  });

  // 右鍵選單：指令來自登錄表（名稱、快捷鍵、能不能用都和命令面板一致）。
  const fromRegistry = (...ids: (string | [string, "hideWhenDisabled"])[]): MenuItem[] =>
    ids.flatMap((id) => {
      const item = Array.isArray(id) ? menuCommand?.(id[0], true) : menuCommand?.(id);
      return item ? [item] : [];
    });
  const menuItems: MenuItem[] = [
    ...fromRegistry("file.open", "view.preview"),
    ...(selectionIsArchive
      ? [{ label: "用預設程式開啟", action: () => void api.openItem(firstSelected.path).catch(() => {}) }]
      : []),
    ...fromRegistry(["file.extract", "hideWhenDisabled"]),
    { separator: true },
    ...fromRegistry("edit.cut", "edit.copy", "edit.paste"),
    { separator: true },
    ...fromRegistry("file.copy", "file.move", "file.renameOne", "file.rename", "file.newFolder", "file.delete", "file.deletePermanently"),
    { separator: true },
    ...fromRegistry("file.copyPath", "file.hash", "file.reveal", "fav.add", "nav.refresh"),
  ];

  const start = Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN);
  const end = Math.min(entries.length, Math.ceil((scrollTop + viewHeight) / ROW) + OVERSCAN);
  const selectedSize = entries.reduce((sum, x) => (selected.has(x.path) && x.size ? sum + x.size : sum), 0);
  const total = listing?.entries.length ?? 0;
  const summary =
    status ??
    (inArchive ? "壓縮檔（唯讀）・" : "") +
    (selected.size > 0
      ? `已選取 ${selected.size} 個項目${selectedSize ? `（${formatSize(selectedSize)}）` : ""}，共 ${entries.length} 個`
      : filter
        ? `符合 ${entries.length} 個，共 ${total} 個項目`
        : `${total} 個項目`) +
      (showHidden ? "・顯示隱藏項目" : "");

  const currentRoot = listing?.crumbs[0]?.path;

  return (
    <section
      className={`pane${active ? " active" : ""}`}
      onMouseDown={(e) => {
        onActivate();
        // 滑鼠側鍵：擋掉 WebView 預設的上一頁，改成這個窗格的上一頁／下一頁
        if (e.button === 3 || e.button === 4) e.preventDefault();
      }}
      onMouseUp={(e) => {
        if (e.button !== 3 && e.button !== 4) return;
        e.preventDefault();
        if (e.button === 3) back();
        else forward();
        focusList();
      }}
    >
      <div className="pane-toolbar">
        <button title="上一頁（Alt+←）" disabled={nav.back.length === 0} onClick={() => (back(), focusList())}>
          ←
        </button>
        <button title="下一頁（Alt+→）" disabled={nav.forward.length === 0} onClick={() => (forward(), focusList())}>
          →
        </button>
        <button title="上一層（Alt+↑ 或 Backspace）" disabled={!listing?.parent} onClick={() => (up(), focusList())}>
          ↑
        </button>
        <button title="重新整理（Ctrl+R）" onClick={() => (void refresh(), focusList())}>
          ⟳
        </button>
        <button
          ref={driveButtonRef}
          className="drive-button"
          title="切換磁碟（Alt+F1）"
          onClick={() => (driveMenu ? setDriveMenu(null) : openDriveMenu())}
        >
          {currentRoot ? driveName(currentRoot) : "磁碟"} ▾
        </button>
        {editingPath ? (
          <input
            ref={pathRef}
            className="path-input"
            value={pathText}
            spellCheck={false}
            onChange={(e) => {
              const text = e.target.value;
              // 和 VS Code 一樣：路徑列打「>」改開命令面板
              if (text.startsWith(">") && onOpenPalette) {
                setEditingPath(false);
                onOpenPalette(text.slice(1));
                return;
              }
              setPathText(text);
            }}
            onBlur={() => setEditingPath(false)}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter") void submitPath();
              if (e.key === "Escape") {
                setEditingPath(false);
                listRef.current?.focus();
              }
            }}
          />
        ) : (
          <div className="crumbs" title="點空白處或按 Ctrl+L 直接輸入路徑" onClick={startEditingPath}>
            {listing?.crumbs.map((c, i) => (
              <span key={c.path} className="crumb-wrap">
                {i > 0 && <span className="crumb-sep">›</span>}
                <button
                  className="crumb"
                  onClick={(e) => {
                    e.stopPropagation();
                    void navigate(c.path);
                    focusList();
                  }}
                >
                  {c.label}
                </button>
              </span>
            ))}
          </div>
        )}
        <input
          ref={filterRef}
          className="filter-input"
          placeholder="篩選（Ctrl+F）"
          title="篩選目前的清單，可用萬用字元 * 與 ?（Ctrl+F）"
          value={filter}
          spellCheck={false}
          onChange={(e) => {
            setFilter(e.target.value);
            setCursor(0);
          }}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Escape") {
              setFilter("");
              listRef.current?.focus();
            }
            if (e.key === "Enter" || e.key === "ArrowDown") {
              e.preventDefault();
              listRef.current?.focus();
              moveCursor(0, false);
            }
          }}
        />
      </div>

      <div className="list-header" role="row">
        {COLUMNS.map(({ column, label, className }) => {
          const current = sort.column === column;
          return (
            <button
              key={column}
              type="button"
              role="columnheader"
              className={`${className} sort-header${current ? " sorted" : ""}`}
              aria-sort={current ? (sort.descending ? "descending" : "ascending") : "none"}
              title={`依${label}排序（再按一次反轉）`}
              tabIndex={-1}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => changeSort(column)}
            >
              {label}
              {current && <span className="sort-arrow">{sort.descending ? "▼" : "▲"}</span>}
            </button>
          );
        })}
      </div>

      <div
        ref={listRef}
        className="list"
        tabIndex={0}
        onKeyDown={onKeyDown}
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
        onContextMenu={(e) => onContextMenu(e, null)}
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) setSelected(new Set());
        }}
      >
        <div style={{ height: entries.length * ROW, position: "relative" }}>
          {entries.slice(start, end).map((entry, offset) => {
            const index = start + offset;
            const isSelected = selected.has(entry.path);
            const mark = compareMarks?.get(markKey(entry.path));
            const isCut = cutKeys?.has(markKey(entry.path));
            const isEditing = editing?.path === entry.path;
            return (
              <div
                key={entry.path}
                className={`row${isSelected ? " selected" : ""}${index === cursor && active ? " cursor" : ""}${entry.hidden ? " hidden-item" : ""}${isCut ? " cut" : ""}${mark ? ` cmp-${mark.status}` : ""}`}
                title={mark?.title}
                style={{ top: index * ROW, height: ROW }}
                onMouseDown={(e) => {
                  if (e.button === 0) clickRow(index, e);
                }}
                onDoubleClick={() => open(entry)}
                draggable={entry.isDir}
                onDragStart={(e) => {
                  // 拖曳資料夾到側邊欄加入我的最愛；拖曳的是已選取的列時一起帶上其他選取的資料夾
                  const folders = isSelected
                    ? entries.filter((x) => x.isDir && selected.has(x.path)).map((x) => x.path)
                    : [entry.path];
                  e.dataTransfer.setData(FOLDER_DRAG_TYPE, JSON.stringify(folders));
                  e.dataTransfer.setData("text/plain", folders.join("\r\n"));
                  e.dataTransfer.effectAllowed = "link";
                }}
                onContextMenu={(e) => {
                  e.stopPropagation();
                  onContextMenu(e, index);
                }}
              >
                <span className="col-name">
                  <span className={`icon ${entry.isDir ? "icon-dir" : "icon-file"}`} aria-hidden />
                  {isEditing ? (
                    <input
                      ref={editRef}
                      className="rename-input"
                      aria-label="新名稱"
                      value={editing.text}
                      spellCheck={false}
                      autoFocus
                      onFocus={(e) => {
                        if (e.currentTarget.dataset.selected) return;
                        e.currentTarget.dataset.selected = "1";
                        e.currentTarget.setSelectionRange(0, stemLength(entry.name, entry.isDir));
                      }}
                      onChange={(e) => setEditing({ path: entry.path, text: e.target.value })}
                      onMouseDown={(e) => e.stopPropagation()}
                      onDoubleClick={(e) => e.stopPropagation()}
                      onBlur={() => {
                        if (!skipBlur.current) void commitRename();
                      }}
                      onKeyDown={(e) => {
                        e.stopPropagation();
                        if (e.key === "Enter") {
                          e.preventDefault();
                          void commitRename();
                        } else if (e.key === "Escape") {
                          e.preventDefault();
                          finishEditing();
                        }
                      }}
                    />
                  ) : (
                    entry.name
                  )}
                  {entry.isLink && <span className="link-badge">連結</span>}
                </span>
                <span className="col-date">{formatDate(entry.modified)}</span>
                <span className="col-type">{typeLabel(entry.name, entry.isDir)}</span>
                <span className="col-size">{entry.isDir ? "" : formatSize(entry.size)}</span>
              </div>
            );
          })}
        </div>
        {listing && entries.length === 0 && (
          <div className="empty">
            {filter ? "沒有符合篩選的項目" : hideSame && compareMarks && total > 0 ? "兩側內容相同" : "這個資料夾是空的"}
          </div>
        )}
      </div>

      <div className={`pane-status${status ? " notice" : ""}`}>{summary}</div>

      {driveMenu && (
        <DriveMenu
          x={driveMenu.x}
          y={driveMenu.y}
          current={listing?.path}
          onPick={pickDrive}
          onClose={closeDriveMenu}
        />
      )}
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menuItems} onClose={() => setMenu(null)} />}
      {previewing && entries[cursor] && (
        <PreviewOverlay
          path={entries[cursor].path}
          position={{ index: cursor, total: entries.length }}
          onClose={() => {
            setPreviewing(false);
            listRef.current?.focus();
          }}
          onMove={(delta) => moveCursor(cursor + delta, false)}
        />
      )}
    </section>
  );
});
