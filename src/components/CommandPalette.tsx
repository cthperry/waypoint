import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { matchesChord, rankCommands, shortcutLabel, type Command } from "../lib/commands";
import "./sidebar.css";

interface Props<C> {
  commands: readonly Command<C>[];
  ctx: C;
  initialQuery?: string;
  recent: readonly string[];
  /** 執行指令（命令面板已經關閉）。 */
  onRun: (command: Command<C>) => void;
  onClose: () => void;
}

/** 名稱中符合的字加粗。 */
function Highlight({ text, positions }: { text: string; positions: number[] }) {
  if (positions.length === 0) return <>{text}</>;
  const marks = new Set(positions);
  return (
    <>
      {[...text].map((ch, i) =>
        marks.has(i) ? (
          <mark key={i} className="palette-hit">
            {ch}
          </mark>
        ) : (
          ch
        ),
      )}
    </>
  );
}

/**
 * 命令面板（Ctrl+Shift+P）：模糊搜尋所有指令，顯示快捷鍵；↑／↓ 選擇，Enter 對作用中的窗格執行，Esc 關閉。
 * 停用的指令列在最後並呈灰色，不能執行。
 */
export function CommandPalette<C>({ commands, ctx, initialQuery = "", recent, onRun, onClose }: Props<C>) {
  const [query, setQuery] = useState(initialQuery);
  const [cursor, setCursor] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const ranked = useMemo(() => rankCommands(commands, query, ctx, recent), [commands, query, ctx, recent]);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);
  useEffect(() => setCursor(0), [query]);
  useLayoutEffect(() => {
    listRef.current?.querySelector(".palette-item.cursor")?.scrollIntoView({ block: "nearest" });
  }, [cursor, ranked]);

  const run = (index: number) => {
    const item = ranked[index];
    if (item?.enabled) onRun(item.command);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    const stop = () => e.preventDefault();
    const last = ranked.length - 1;
    if (e.key === "Escape" || matchesChord(e, "Ctrl+Shift+P")) return stop(), onClose();
    if (e.key === "ArrowDown") return stop(), setCursor((c) => (c >= last ? 0 : c + 1));
    if (e.key === "ArrowUp") return stop(), setCursor((c) => (c <= 0 ? last : c - 1));
    if (e.key === "PageDown") return stop(), setCursor((c) => Math.min(last, c + 8));
    if (e.key === "PageUp") return stop(), setCursor((c) => Math.max(0, c - 8));
    if (e.key === "Enter") return stop(), run(cursor);
    // 面板開著時 Tab 不讓焦點跑到後面的清單
    if (e.key === "Tab") return stop();
  };

  return (
    <div
      className="palette-backdrop"
      onMouseDown={(e) => {
        if (e.target !== e.currentTarget) return;
        // 擋掉預設動作，否則點背景會讓焦點落到 body，而不是關閉時還回去的清單
        e.preventDefault();
        onClose();
      }}
    >
      <div className="palette" role="dialog" aria-modal="true" aria-label="命令面板" onKeyDown={onKeyDown}>
        <input
          ref={inputRef}
          className="palette-input"
          value={query}
          placeholder="輸入指令名稱，例如「複製」、「分頁」、「copy」"
          spellCheck={false}
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-list"
          aria-activedescendant={ranked[cursor] ? `palette-${cursor}` : undefined}
          onChange={(e) => setQuery(e.target.value.replace(/^>\s*/, ""))}
        />
        <div ref={listRef} id="palette-list" className="palette-list" role="listbox">
          {ranked.length === 0 && <div className="palette-empty">沒有符合的指令</div>}
          {ranked.map((r, i) => {
            const shortcut = shortcutLabel(r.command);
            return (
              <div
                key={r.command.id}
                id={`palette-${i}`}
                role="option"
                aria-selected={i === cursor}
                aria-disabled={!r.enabled}
                className={`palette-item${i === cursor ? " cursor" : ""}${r.enabled ? "" : " disabled"}`}
                onMouseMove={() => i !== cursor && setCursor(i)}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => run(i)}
              >
                <span className="palette-category">{r.command.category}</span>
                <span className="palette-title">
                  <Highlight text={r.command.title} positions={r.positions} />
                </span>
                {shortcut && <kbd className="palette-key">{shortcut}</kbd>}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
