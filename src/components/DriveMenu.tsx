import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type Drive } from "../api";
import { formatSize } from "../lib/format";

interface Props {
  x: number;
  y: number;
  current: string | undefined;
  onPick: (path: string) => void;
  onClose: () => void;
}

const KIND_LABEL: Record<Drive["kind"], string> = {
  fixed: "本機磁碟",
  removable: "卸除式磁碟",
  network: "網路磁碟",
  cdrom: "光碟機",
  ram: "RAM 磁碟",
  other: "磁碟",
};

/** 「C:\」→「C:」；其他路徑原樣顯示。 */
export const driveName = (path: string) => (/^[a-z]:\\?$/i.test(path) ? path.slice(0, 2).toUpperCase() : path);

/** 目前路徑所在的磁碟根目錄（不分大小寫比對最長前綴）。 */
export function driveOf(path: string | undefined, drives: Drive[]): Drive | undefined {
  if (!path) return undefined;
  const p = path.toLowerCase();
  return drives
    .filter((d) => p.startsWith(d.path.toLowerCase()) || p === d.path.toLowerCase().replace(/\\$/, ""))
    .sort((a, b) => b.path.length - a.path.length)[0];
}

/** 磁碟選單：方向鍵與 Enter 選擇，直接按磁碟字母也能跳過去，Esc 或點外面關閉。 */
export function DriveMenu({ x, y, current, onPick, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [drives, setDrives] = useState<Drive[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [cursor, setCursor] = useState(0);
  const [pos, setPos] = useState({ left: x, top: y });

  useEffect(() => {
    let alive = true;
    api
      .listDrives()
      .then((list) => {
        if (!alive) return;
        setDrives(list);
        const here = driveOf(current, list);
        setCursor(Math.max(0, here ? list.indexOf(here) : 0));
      })
      .catch((e) => alive && setError(String(e instanceof Error ? e.message : e)));
    return () => {
      alive = false;
    };
  }, [current]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const { width, height } = el.getBoundingClientRect();
    setPos({ left: Math.max(4, Math.min(x, window.innerWidth - width - 4)), top: Math.max(4, Math.min(y, window.innerHeight - height - 4)) });
  }, [x, y, drives]);

  useEffect(() => {
    const close = (e: Event) => {
      if (e instanceof MouseEvent && ref.current?.contains(e.target as Node)) return;
      onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      const list = drives ?? [];
      const stop = () => (e.preventDefault(), e.stopPropagation());
      if (e.key === "Escape") return stop(), onClose();
      if (e.key === "ArrowDown") return stop(), setCursor((c) => Math.min(list.length - 1, c + 1));
      if (e.key === "ArrowUp") return stop(), setCursor((c) => Math.max(0, c - 1));
      if (e.key === "Home") return stop(), setCursor(0);
      if (e.key === "End") return stop(), setCursor(list.length - 1);
      if (e.key === "Enter") {
        stop();
        const d = list[cursor];
        if (d) onPick(d.path);
        return;
      }
      if (/^[a-z]$/i.test(e.key) && !e.ctrlKey && !e.altKey && !e.metaKey) {
        const d = list.find((d) => d.path.toLowerCase().startsWith(`${e.key.toLowerCase()}:`));
        stop();
        if (d) onPick(d.path);
        return;
      }
      // 選單開著時其他按鍵不傳給背後的清單
      stop();
    };
    window.addEventListener("mousedown", close, true);
    window.addEventListener("blur", close);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("mousedown", close, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [drives, cursor, onClose, onPick]);

  const here = drives ? driveOf(current, drives) : undefined;

  return (
    <div ref={ref} className="context-menu drive-menu" style={pos} role="menu" aria-label="切換磁碟" onMouseDown={(e) => e.preventDefault()}>
      {error && <div className="drive-empty">讀取磁碟失敗：{error}</div>}
      {!error && !drives && <div className="drive-empty">讀取磁碟中…</div>}
      {drives?.map((d, i) => {
        const used = d.total && d.free != null ? 1 - d.free / d.total : null;
        return (
          <button
            key={d.path}
            role="menuitem"
            className={`menu-item drive-item${i === cursor ? " cursor" : ""}${d === here ? " current" : ""}`}
            onMouseEnter={() => setCursor(i)}
            onClick={() => onPick(d.path)}
            title={d.path}
          >
            <span className="drive-letter">{driveName(d.path)}</span>
            <span className="drive-info">
              <span className="drive-label">{d.label || KIND_LABEL[d.kind]}</span>
              {used != null ? (
                <>
                  <span className={`drive-bar${used > 0.9 ? " full" : ""}`}>
                    <span style={{ width: `${Math.round(used * 100)}%` }} />
                  </span>
                  <span className="drive-free">
                    {formatSize(d.free)} 可用，共 {formatSize(d.total)}
                  </span>
                </>
              ) : (
                <span className="drive-free">{d.kind === "cdrom" || d.kind === "removable" ? "沒有媒體" : KIND_LABEL[d.kind]}</span>
              )}
            </span>
          </button>
        );
      })}
    </div>
  );
}
