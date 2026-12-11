import { useEffect, useRef, useState } from "react";
import type { Drive, Place } from "../api";
import { formatSize } from "../lib/format";
import { dropIndex, type Favorite } from "../lib/favorites";
import { samePath } from "../lib/navigator";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import { driveName } from "./DriveMenu";
import { FOLDER_DRAG_TYPE } from "./Pane";
import "./sidebar.css";

/** 側邊欄內部重新排序我的最愛用的拖曳格式（值是索引）。 */
const FAVORITE_DRAG_TYPE = "application/x-perry-favorite";

export const MIN_SIDEBAR = 150;
export const MAX_SIDEBAR = 480;

interface Props {
  width: number;
  favorites: readonly Favorite[];
  drives: readonly Drive[];
  places: readonly Place[];
  /** 作用中窗格的路徑（標示目前所在位置）。 */
  currentPath: string | undefined;
  /** 最近移除的項目（顯示「復原」）。 */
  removed: Favorite | null;
  onNavigate: (path: string, otherPane?: boolean) => void;
  onAddFolders: (paths: string[], at: number) => void;
  onMove: (from: number, to: number) => void;
  onRename: (index: number, name: string) => void;
  onRemove: (index: number) => void;
  onUndoRemove: () => void;
  onDismissRemoved: () => void;
  onResize: (width: number) => void;
  onCollapse: () => void;
  /** 把焦點還給作用中窗格的清單。 */
  onFocusList: () => void;
}

interface DropMark {
  index: number;
  after: boolean;
}

function readFolders(dt: DataTransfer): string[] | null {
  const raw = dt.getData(FOLDER_DRAG_TYPE);
  if (!raw) return null;
  try {
    const list = JSON.parse(raw);
    return Array.isArray(list) ? list.filter((p): p is string => typeof p === "string") : null;
  } catch {
    return null;
  }
}

const isOurDrag = (dt: DataTransfer) => dt.types.includes(FOLDER_DRAG_TYPE) || dt.types.includes(FAVORITE_DRAG_TYPE);

/**
 * 左側欄（Ctrl+B 開關）：我的最愛、磁碟、常用位置。點一下在作用中的窗格開啟。
 * 我的最愛可以拖曳排序、從清單或分頁拖資料夾進來、右鍵改名或移除（可復原）。
 * 按鈕不搶焦點，操作完鍵盤仍在檔案清單上。
 */
export function Sidebar(props: Props) {
  const { width, favorites, drives, places, currentPath, removed } = props;
  const [menu, setMenu] = useState<{ x: number; y: number; index: number } | null>(null);
  const [editing, setEditing] = useState<number | null>(null);
  const [drop, setDrop] = useState<DropMark | null>(null);
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const editRef = useRef<HTMLInputElement>(null);
  // 正在改名的項目；Enter／Esc 之後焦點離開輸入框時不再重複處理
  const editingRef = useRef<number | null>(null);
  editingRef.current = editing;

  useEffect(() => {
    if (editing == null) return;
    editRef.current?.focus();
    editRef.current?.select();
  }, [editing]);

  // 「已移除」提示幾秒後自動收起
  useEffect(() => {
    if (!removed) return;
    const timer = setTimeout(props.onDismissRemoved, 8000);
    return () => clearTimeout(timer);
  }, [removed]); // eslint-disable-line react-hooks/exhaustive-deps

  const isCurrent = (path: string) => !!currentPath && samePath(path, currentPath);
  const noFocus = (e: React.MouseEvent) => e.preventDefault();

  const finishEdit = (index: number, name: string | null) => {
    if (editingRef.current !== index) return;
    editingRef.current = null;
    setEditing(null);
    if (name != null) props.onRename(index, name);
    props.onFocusList();
  };

  const markFor = (e: React.DragEvent, index: number): DropMark => {
    const box = e.currentTarget.getBoundingClientRect();
    return { index, after: e.clientY > box.top + box.height / 2 };
  };

  const onDragOverItem = (e: React.DragEvent, index: number) => {
    if (!isOurDrag(e.dataTransfer)) return;
    e.preventDefault();
    e.stopPropagation();
    e.dataTransfer.dropEffect = e.dataTransfer.types.includes(FAVORITE_DRAG_TYPE) ? "move" : "link";
    const mark = markFor(e, index);
    if (drop?.index !== mark.index || drop.after !== mark.after) setDrop(mark);
  };

  const onDropAt = (e: React.DragEvent, mark: DropMark) => {
    e.preventDefault();
    e.stopPropagation();
    setDrop(null);
    setDragFrom(null);
    const moving = e.dataTransfer.getData(FAVORITE_DRAG_TYPE);
    if (moving !== "") {
      const from = Number(moving);
      if (Number.isInteger(from)) props.onMove(from, dropIndex(from, mark.index, mark.after));
    } else {
      const folders = readFolders(e.dataTransfer);
      if (folders?.length) props.onAddFolders(folders, mark.index + (mark.after ? 1 : 0));
    }
    props.onFocusList();
  };

  const menuItems = (index: number): MenuItem[] => {
    const f = favorites[index];
    return [
      { label: "開啟", action: () => props.onNavigate(f.path) },
      { label: "在另一側開啟", action: () => props.onNavigate(f.path, true) },
      { separator: true },
      { label: "重新命名", action: () => setEditing(index) },
      { label: "上移", disabled: index === 0, action: () => props.onMove(index, index - 1) },
      { label: "下移", disabled: index === favorites.length - 1, action: () => props.onMove(index, index + 1) },
      { separator: true },
      { label: "從我的最愛移除", action: () => props.onRemove(index) },
    ];
  };

  const startResize = (e: React.PointerEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const startWidth = width;
    const el = e.currentTarget as HTMLElement;
    el.setPointerCapture(e.pointerId);
    const onMove = (ev: PointerEvent) =>
      props.onResize(Math.round(Math.max(MIN_SIDEBAR, Math.min(MAX_SIDEBAR, startWidth + ev.clientX - startX))));
    const onUp = () => {
      el.removeEventListener("pointermove", onMove);
      el.removeEventListener("pointerup", onUp);
      props.onFocusList();
    };
    el.addEventListener("pointermove", onMove);
    el.addEventListener("pointerup", onUp);
  };

  return (
    <aside className="sidebar" style={{ width }} aria-label="側邊欄">
      <div className="sidebar-scroll">
        <section
          className={`side-section favorites${drop && favorites.length === 0 ? " drop-empty" : ""}`}
          onDragOver={(e) => {
            if (!isOurDrag(e.dataTransfer)) return;
            e.preventDefault();
            // 拖到區塊空白處：放在最後
            const mark = { index: Math.max(0, favorites.length - 1), after: favorites.length > 0 };
            if (drop?.index !== mark.index || drop.after !== mark.after) setDrop(mark);
          }}
          onDragLeave={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node)) setDrop(null);
          }}
          onDrop={(e) => onDropAt(e, drop ?? { index: favorites.length, after: false })}
        >
          <header className="side-header">
            <span>我的最愛</span>
            <button className="side-collapse" title="隱藏側邊欄（Ctrl+B）" onMouseDown={noFocus} onClick={props.onCollapse}>
              «
            </button>
          </header>
          {favorites.length === 0 && (
            <div className="side-hint">按 Ctrl+D、右鍵「加入我的最愛」，或把資料夾拖到這裡</div>
          )}
          {favorites.map((f, i) => (
            <div
              key={f.path}
              className={[
                "side-item",
                "favorite",
                isCurrent(f.path) ? "current" : "",
                dragFrom === i ? "dragging" : "",
                drop?.index === i ? (drop.after ? "drop-after" : "drop-before") : "",
              ]
                .filter(Boolean)
                .join(" ")}
              title={f.path}
              draggable={editing !== i}
              onDragStart={(e) => {
                e.dataTransfer.setData(FAVORITE_DRAG_TYPE, String(i));
                e.dataTransfer.effectAllowed = "move";
                setDragFrom(i);
              }}
              onDragEnd={() => {
                setDragFrom(null);
                setDrop(null);
              }}
              onDragOver={(e) => onDragOverItem(e, i)}
              onDrop={(e) => onDropAt(e, markFor(e, i))}
              onContextMenu={(e) => {
                e.preventDefault();
                e.stopPropagation();
                setMenu({ x: e.clientX, y: e.clientY, index: i });
              }}
            >
              {editing === i ? (
                <input
                  ref={editRef}
                  className="side-rename"
                  defaultValue={f.name}
                  spellCheck={false}
                  aria-label="我的最愛名稱"
                  onKeyDown={(e) => {
                    e.stopPropagation();
                    if (e.key === "Enter") finishEdit(i, e.currentTarget.value);
                    if (e.key === "Escape") finishEdit(i, null);
                  }}
                  onBlur={(e) => finishEdit(i, e.currentTarget.value)}
                />
              ) : (
                <>
                  {/* 用 div 而不是 button：按鈕上按下滑鼠不能開始拖曳；點選後 onNavigate 會把焦點還給清單 */}
                  <div className="side-link" role="button" onClick={() => props.onNavigate(f.path)}>
                    <span className="icon icon-dir star" aria-hidden />
                    <span className="side-name">{f.name}</span>
                  </div>
                  <button
                    className="side-remove"
                    title="從我的最愛移除"
                    aria-label={`從我的最愛移除 ${f.name}`}
                    onMouseDown={noFocus}
                    onClick={() => props.onRemove(i)}
                  >
                    ×
                  </button>
                </>
              )}
            </div>
          ))}
          {removed && (
            <div className="side-undo" role="status">
              <span>已移除「{removed.name}」</span>
              <button onMouseDown={noFocus} onClick={props.onUndoRemove}>
                復原
              </button>
            </div>
          )}
        </section>

        <section className="side-section drives">
          <header className="side-header">
            <span>磁碟</span>
          </header>
          {drives.map((d) => {
            const used = d.total && d.free != null ? 1 - d.free / d.total : null;
            return (
              <button
                key={d.path}
                className={`side-item side-link drive${currentPath && currentPath.toLowerCase().startsWith(d.path.toLowerCase()) ? " current" : ""}`}
                title={d.free != null ? `${d.path}：${formatSize(d.free)} 可用，共 ${formatSize(d.total)}` : d.path}
                onMouseDown={noFocus}
                onClick={() => props.onNavigate(d.path)}
              >
                <span className="icon icon-drive" aria-hidden />
                <span className="side-name">
                  {d.label ? `${d.label}（${driveName(d.path)}）` : driveName(d.path)}
                  {used != null && (
                    <span className={`side-bar${used > 0.9 ? " full" : ""}`}>
                      <span style={{ width: `${Math.round(used * 100)}%` }} />
                    </span>
                  )}
                </span>
                {d.free != null && <span className="side-free">{formatSize(d.free)}</span>}
              </button>
            );
          })}
        </section>

        {places.length > 0 && (
          <section className="side-section places">
            <header className="side-header">
              <span>常用位置</span>
            </header>
            {places.map((p) => (
              <button
                key={p.id}
                className={`side-item side-link place${isCurrent(p.path) ? " current" : ""}`}
                title={p.path}
                onMouseDown={noFocus}
                onClick={() => props.onNavigate(p.path)}
              >
                <span className={`icon icon-dir place-${p.id}`} aria-hidden />
                <span className="side-name">{p.label}</span>
              </button>
            ))}
          </section>
        )}
      </div>
      <div className="sidebar-resizer" title="拖曳調整寬度" onPointerDown={startResize} />
      {menu && favorites[menu.index] && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={menuItems(menu.index)}
          onClose={() => {
            setMenu(null);
            props.onFocusList();
          }}
        />
      )}
    </aside>
  );
}
