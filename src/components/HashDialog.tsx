import { useEffect, useRef, useState } from "react";
import { compareApi, nextTaskId, type HashResult } from "../compareApi";
import { formatSize } from "../lib/format";
import { Dialog } from "./Dialog";
import "./compare.css";

interface Props {
  paths: string[];
  onClose: () => void;
}

/** 在背景計算所選檔案的 SHA-256，顯示進度，完成後可複製結果。 */
export function HashDialog({ paths, onClose }: Props) {
  const [results, setResults] = useState<HashResult[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number; current: string | null } | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const task = useRef<number | null>(null);

  useEffect(() => {
    const id = nextTaskId();
    task.current = id;
    const unlisten = compareApi.onHashProgress((eventId, p) => {
      if (eventId === id) setProgress(p);
    });
    compareApi
      .hashFiles(id, paths)
      .then(setResults)
      .catch((e: Error) => setError(e.message))
      .finally(() => {
        task.current = null;
      });
    return () => {
      void compareApi.cancelTask(id).catch(() => {});
      void unlisten.then((f) => f());
    };
  }, [paths]);

  const running = !results && !error;
  const copy = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(key);
    } catch {
      setError("無法寫入剪貼簿");
    }
  };
  const done = results?.filter((r): r is HashResult & { hash: string } => !!r.hash) ?? [];
  const percent = progress && progress.total > 0 ? Math.min(100, (progress.done / progress.total) * 100) : 0;

  return (
    <Dialog
      title="SHA-256"
      wide
      onCancel={onClose}
      actions={
        <>
          {done.length > 1 && (
            <button onClick={() => void copy("*", done.map((r) => `${r.hash}  ${r.name}`).join("\r\n"))}>
              {copied === "*" ? "已複製全部" : "複製全部"}
            </button>
          )}
          {running ? (
            <button
              onClick={() => {
                if (task.current != null) void compareApi.cancelTask(task.current);
              }}
            >
              取消
            </button>
          ) : (
            <button className="primary" onClick={onClose}>
              關閉
            </button>
          )}
        </>
      }
    >
      {running && (
        <>
          <p className="muted">
            計算中…{progress?.current ? `（${progress.current}）` : ""}
            {progress && progress.total > 0 ? ` ${formatSize(progress.done)} / ${formatSize(progress.total)}` : ""}
          </p>
          <div className="hash-progress" role="progressbar" aria-valuenow={Math.round(percent)} aria-valuemin={0} aria-valuemax={100}>
            <div style={{ width: `${percent}%` }} />
          </div>
        </>
      )}
      {error && <p className="error">{error === "已取消" ? "已取消計算" : `無法計算：${error}`}</p>}
      {results && (
        <div className="hash-list">
          {results.map((r) => (
            <div key={r.path} className="hash-item" title={r.path}>
              <span className="hash-name">{r.name}</span>
              {r.hash ? (
                <>
                  <span className="hash-value">{r.hash}</span>
                  <button onClick={() => void copy(r.path, r.hash!)}>{copied === r.path ? "已複製" : "複製"}</button>
                </>
              ) : (
                <span className="hash-value error">{r.error}</span>
              )}
            </div>
          ))}
        </div>
      )}
    </Dialog>
  );
}
