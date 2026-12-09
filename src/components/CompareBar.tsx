import { useState } from "react";
import { countsText, differences, foldersWithDifferences } from "../lib/compare";
import type { CompareController } from "./useCompare";
import "./compare.css";

interface Props {
  compare: CompareController;
  /** 在兩側選取不同與僅單側的項目。 */
  onSelectDifferences: () => void;
  /** 兩側一起進入某個子資料夾（相對路徑）。 */
  onOpenFolder: (relative: string) => void;
  onRerun: () => void;
}

/** 比對模式時顯示在狀態列上方的小工具列：統計、選項與動作。 */
export function CompareBar({ compare, onSelectDifferences, onOpenFolder, onRerun }: Props) {
  const [showFolders, setShowFolders] = useState(false);
  const s = compare.session;
  if (!s) return null;
  const report = s.report;
  const running = s.taskId != null;
  const folders = report ? foldersWithDifferences(report) : [];
  const hasDifferences = !!report && differences(report.counts) > 0;

  return (
    <div className="compare-bar" role="toolbar" aria-label="資料夾比對">
      <strong>資料夾比對</strong>
      <span className="compare-summary" title={report?.errors.join("\n") || undefined}>
        {running ? (
          compare.progressLabel
        ) : s.error ? (
          <span className="error">無法比對：{s.error}</span>
        ) : report ? (
          <>
            <span className="cmp-legend cmp-leftOnly">只在左側 {report.counts.leftOnly}</span>
            <span className="cmp-legend cmp-rightOnly">只在右側 {report.counts.rightOnly}</span>
            <span className="cmp-legend cmp-different">不同 {report.counts.different}</span>
            <span className="cmp-legend cmp-same">相同 {report.counts.same}</span>
            {report.options.recursive && <span className="muted">含子資料夾共：{countsText(report.total)}</span>}
            {report.errors.length > 0 && <span className="error">（{report.errors.length} 個項目無法讀取）</span>}
          </>
        ) : null}
      </span>

      <label className="check" title="往下比對兩側都有的子資料夾">
        <input
          type="checkbox"
          checked={s.options.recursive}
          onChange={(e) => compare.setOptions({ recursive: e.target.checked })}
        />
        含子資料夾
      </label>
      <label className="check" title="大小相同的檔案再用 SHA-256 比對內容（較慢，不看修改時間）">
        <input type="checkbox" checked={s.options.content} onChange={(e) => compare.setOptions({ content: e.target.checked })} />
        比對內容
      </label>

      {running ? (
        <button onClick={compare.cancel}>取消</button>
      ) : (
        <>
          <button disabled={!hasDifferences} onClick={onSelectDifferences} title="選取後按 F5 即可複製到另一側">
            選取不同與僅單側的項目
          </button>
          <button
            className={s.diffOnly ? "pressed" : ""}
            aria-pressed={s.diffOnly}
            disabled={!report}
            onClick={() => compare.setDiffOnly(!s.diffOnly)}
          >
            只顯示差異
          </button>
          {folders.length > 0 && (
            <span className="compare-folders">
              <button aria-expanded={showFolders} onClick={() => setShowFolders((v) => !v)}>
                有差異的子資料夾（{folders.length}）▾
              </button>
              {showFolders && (
                <div className="compare-folder-list" role="menu" onMouseLeave={() => setShowFolders(false)}>
                  {folders.map((f) => (
                    <button
                      key={f.relative}
                      role="menuitem"
                      title="兩側一起進入這個資料夾"
                      onClick={() => {
                        setShowFolders(false);
                        onOpenFolder(f.relative);
                      }}
                    >
                      <span className="compare-folder-name">{f.relative}</span>
                      <span className="muted">{countsText(f.counts, "、")}</span>
                    </button>
                  ))}
                </div>
              )}
            </span>
          )}
          <button onClick={onRerun} title="重新比對">
            ⟳
          </button>
        </>
      )}
      <button onClick={compare.stop} title="Ctrl+Shift+D">
        結束比對
      </button>
    </div>
  );
}
