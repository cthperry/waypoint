import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { formatDate, formatSize } from "../lib/format";
import {
  canUseFastIndex,
  clampCursor,
  describeResult,
  describeStatus,
  utcOffsetMinutes,
  type SearchHit,
  type SearchResponse,
  type SearchStatus,
} from "../lib/search";
import { searchApi } from "../searchApi";
import "./SearchPanel.css";

interface Props {
  open: boolean;
  /** 作用中窗格的資料夾，「只搜尋目前資料夾」用。 */
  activeFolder: () => string;
  /** 跳到項目所在的資料夾並選取它。 */
  onReveal: (hit: SearchHit) => void;
  onClose: () => void;
}

const LIMIT = 500;
const ROW = 28;
const DEBOUNCE_MS = 80;
const ZHUYIN_KEY = "perry.search.zhuyin";

const HELP =
  "多個詞以空白分隔（全部符合）・拼音全拼或首字：bg 找「報告」・*.pdf・!排除・ext:pdf・type:dir・size:>10mb・dm:2026-01-01";

/** 整台電腦檔名搜尋（Ctrl+E）：邊打邊找，Enter 跳到所在資料夾，Ctrl+Enter 直接開啟。 */
export function SearchPanel({ open, activeFolder, onReveal, onClose }: Props) {
  const [text, setText] = useState("");
  const [inFolder, setInFolder] = useState(false);
  const [scope, setScope] = useState<string | null>(null);
  const [zhuyin, setZhuyin] = useState(() => localStorage.getItem(ZHUYIN_KEY) === "1");
  const [status, setStatus] = useState<SearchStatus | null>(null);
  const [result, setResult] = useState<SearchResponse | null>(null);
  const [cursor, setCursor] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const seq = useRef(0);
  const lastKey = useRef("");

  useEffect(() => {
    const unlisten = searchApi.onStatus(setStatus);
    return () => {
      void unlisten.then((f) => f());
    };
  }, []);

  // 開啟時：記下目前資料夾、聚焦輸入框；還沒有索引就開始建立。
  useEffect(() => {
    if (!open) return;
    setScope(activeFolder());
    requestAnimationFrame(() => {
      inputRef.current?.focus();
      inputRef.current?.select();
    });
    searchApi
      .status()
      .then((s) => {
        setStatus(s);
        if (!s.building && s.roots.length === 0) return searchApi.start(null, false).then(setStatus);
      })
      .catch((e) => setNotice(`無法建立索引：${(e as Error).message}`));
    // activeFolder 每次重新產生，只在開啟時讀一次。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  // 邊打邊找；索引有新的位置完成、或即時更新套用了變更時也重新查一次。
  const indexed = status?.total ?? 0;
  const changes = status?.changes ?? 0;
  useEffect(() => {
    if (!open) return;
    const query = text.trim();
    const effectiveScope = inFolder ? scope : null;
    const key = JSON.stringify([query, zhuyin, effectiveScope]);
    const id = ++seq.current;
    if (!query) {
      setResult(null);
      lastKey.current = key;
      return;
    }
    const timer = setTimeout(async () => {
      try {
        const r = await searchApi.query(query, {
          limit: LIMIT,
          zhuyin,
          scope: effectiveScope,
          utcOffsetMinutes: utcOffsetMinutes(),
        });
        if (id !== seq.current) return;
        setResult(r);
        setNotice(null);
        if (lastKey.current !== key) {
          lastKey.current = key;
          setCursor(0);
          listRef.current?.scrollTo({ top: 0 });
        } else {
          setCursor((c) => clampCursor(c, r.hits.length));
        }
      } catch (e) {
        if (id === seq.current) setNotice(`搜尋失敗：${(e as Error).message}`);
      }
    }, DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [open, text, zhuyin, inFolder, scope, indexed, changes]);

  if (!open) return null;

  const hits = result?.hits ?? [];

  const moveTo = (index: number) => {
    const i = clampCursor(index, hits.length);
    setCursor(i);
    const el = listRef.current;
    if (!el) return;
    const top = i * ROW;
    if (top < el.scrollTop) el.scrollTop = top;
    else if (top + ROW > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW - el.clientHeight;
  };

  const reveal = (hit: SearchHit | undefined) => {
    if (!hit) return;
    // 跳過去也算用過，常用的之後排前面（直接開啟的由 open_item 記錄）。
    void searchApi.recordOpen(hit.path).catch(() => {});
    onReveal(hit);
  };

  const openHit = (hit: SearchHit | undefined) => {
    if (!hit) return;
    api.openItem(hit.path).catch((e) => setNotice(`無法開啟：${(e as Error).message}`));
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    // 搜尋框裡的按鍵不要觸發主畫面的快捷鍵（例如 Ctrl+W 關分頁）。
    e.stopPropagation();
    const page = Math.max(1, Math.floor((listRef.current?.clientHeight ?? 400) / ROW) - 1);
    const handled = () => e.preventDefault();
    if (e.key === "Escape") return handled(), onClose();
    if (e.key === "ArrowDown") return handled(), moveTo(cursor + 1);
    if (e.key === "ArrowUp") return handled(), moveTo(cursor - 1);
    if (e.key === "PageDown") return handled(), moveTo(cursor + page);
    if (e.key === "PageUp") return handled(), moveTo(cursor - page);
    if (e.key === "Enter" && e.ctrlKey) return handled(), openHit(hits[cursor]);
    if (e.key === "Enter") return handled(), reveal(hits[cursor]);
    if (e.ctrlKey && e.key.toLowerCase() === "e") {
      handled();
      inputRef.current?.select();
      return;
    }
    if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "c" && hits[cursor]) {
      handled();
      navigator.clipboard
        .writeText(hits[cursor].path)
        .then(() => setNotice("已複製路徑"))
        .catch(() => setNotice("無法寫入剪貼簿"));
    }
  };

  const toggleZhuyin = (on: boolean) => {
    setZhuyin(on);
    localStorage.setItem(ZHUYIN_KEY, on ? "1" : "0");
  };

  const rebuild = () => {
    searchApi
      .start(null, false)
      .then(setStatus)
      .catch((e) => setNotice(`無法建立索引：${(e as Error).message}`));
  };

  const indexScope = () => {
    if (!scope) return;
    searchApi
      .start([scope], true)
      .then(setStatus)
      .catch((e) => setNotice(`無法建立索引：${(e as Error).message}`));
  };

  const folderLabel = scope ? scope.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || scope : "";
  const summary = notice ?? (result ? describeResult(result, hits.length) : HELP);
  const scopeMissing = inFolder && result && !result.scopeIndexed && !status?.building;

  return (
    <div className="search-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="search-panel" role="dialog" aria-modal="true" aria-label="搜尋檔案" onKeyDown={onKeyDown}>
        <div className="search-top">
          <input
            ref={inputRef}
            className="search-input"
            placeholder="搜尋整台電腦的檔名（拼音首字也可以，例如 bg 找「報告」）"
            value={text}
            spellCheck={false}
            onChange={(e) => setText(e.target.value)}
          />
          <button onClick={onClose} title="關閉（Esc）">
            ×
          </button>
        </div>

        <div className="search-options">
          <label className="check" title={scope ?? ""}>
            <input type="checkbox" checked={inFolder} onChange={(e) => setInFolder(e.target.checked)} />
            只搜尋目前資料夾{folderLabel ? `（${folderLabel}）` : ""}
          </label>
          <label className="check" title="接受注音首字，例如ㄅㄍ或在英文輸入模式按注音鍵位 1e 找「報告」">
            <input type="checkbox" checked={zhuyin} onChange={(e) => toggleZhuyin(e.target.checked)} />
            注音首字
          </label>
          <span className="search-index-status" title={describeStatus(status)}>
            {describeStatus(status)}
          </span>
          {status?.building ? (
            <button onClick={() => void searchApi.cancel()}>停止</button>
          ) : (
            <button onClick={rebuild} title="重新掃描所有位置">
              重建索引
            </button>
          )}
        </div>

        <div className="search-header">
          <span>名稱</span>
          <span>位置</span>
          <span className="col-size">大小</span>
          <span>修改日期</span>
        </div>

        <div ref={listRef} className="search-results">
          {hits.map((hit, i) => (
            <div
              key={hit.path}
              className={`search-row${i === cursor ? " cursor" : ""}${hit.hidden ? " hidden-item" : ""}`}
              style={{ height: ROW }}
              title={hit.path}
              onMouseDown={() => setCursor(i)}
              onDoubleClick={() => reveal(hit)}
            >
              <span className="col-name">
                <span className={`icon ${hit.isDir ? "icon-dir" : "icon-file"}`} aria-hidden />
                {hit.name}
              </span>
              <span className="search-folder">{hit.folder}</span>
              <span className="col-size">{hit.isDir ? "" : formatSize(hit.size)}</span>
              <span className="col-date">{formatDate(hit.modified)}</span>
            </div>
          ))}
          {scopeMissing && (
            <div className="search-empty">
              這個資料夾不在索引範圍內。
              <button onClick={indexScope}>為這個資料夾建立索引</button>
            </div>
          )}
        </div>

        <div className={`search-footer${notice || result?.error ? " notice" : ""}`}>
          <span className="search-summary" title={summary}>
            {summary}
          </span>
          {canUseFastIndex(status) && (
            <span className="muted" title="以系統管理員身分執行時，可直接讀取 NTFS 主檔案表，建立索引快很多">
              以系統管理員身分執行可加快索引
            </span>
          )}
          <span className="hints">Enter 到所在資料夾・Ctrl+Enter 開啟・Ctrl+Shift+C 複製路徑・Esc 關閉</span>
        </div>
      </div>
    </div>
  );
}
