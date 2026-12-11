import { useEffect, useRef } from "react";
import type { DeleteFailure, Measure } from "../api";
import { formatSize } from "../lib/format";
import { Dialog } from "./Dialog";

const nameOf = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;

interface ConfirmProps {
  paths: string[];
  measure: Measure | null;
  onConfirm: () => void;
  onCancel: () => void;
}

/** Shift+Delete 的確認：列出數量與大小，預設焦點在「取消」。 */
export function ConfirmPermanentDelete({ paths, measure, onConfirm, onCancel }: ConfirmProps) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  // Dialog 會先把焦點放到第一個按鈕；永久刪除不能復原，改放到「取消」。
  useEffect(() => cancelRef.current?.focus(), []);
  const what = paths.length === 1 ? `「${nameOf(paths[0])}」` : `這 ${paths.length} 個項目`;
  return (
    <Dialog
      title="永久刪除"
      onCancel={onCancel}
      actions={
        <>
          <button className="danger-button" onClick={onConfirm}>
            永久刪除
          </button>
          <button ref={cancelRef} className="primary" onClick={onCancel}>
            取消
          </button>
        </>
      }
    >
      <p>確定要永久刪除{what}嗎？不會放進資源回收筒，也無法復原。</p>
      <p className="dialog-note delete-measure">
        {measure
          ? `共 ${measure.files} 個檔案${measure.folders ? `、${measure.folders} 個資料夾` : ""}，合計 ${formatSize(measure.bytes)}`
          : "正在計算大小…"}
      </p>
    </Dialog>
  );
}

interface FailureProps {
  failure: DeleteFailure;
  remaining: number;
  onRetry: () => void;
  onSkip: () => void;
  onCancel: () => void;
}

/** 刪不掉時：說明是哪個檔案、原因與正在使用它的程式，讓使用者選擇重試或略過。 */
export function DeleteFailureDialog({ failure, remaining, onRetry, onSkip, onCancel }: FailureProps) {
  return (
    <Dialog
      title="無法刪除"
      onCancel={onCancel}
      actions={
        <>
          <button className="primary" onClick={onRetry}>
            重試
          </button>
          <button onClick={onSkip}>略過</button>
          <button onClick={onCancel}>取消</button>
        </>
      }
    >
      <p>
        無法刪除「{nameOf(failure.path)}」：{failure.error}
      </p>
      {failure.path !== failure.item && <p className="dialog-note">位於「{nameOf(failure.item)}」裡面：{failure.path}</p>}
      {failure.holders.length > 0 ? (
        <>
          <p>正在使用這個檔案的程式：</p>
          <ul className="delete-holders">
            {failure.holders.map((h) => (
              <li key={h.pid}>
                {h.name}（PID {h.pid}）
              </li>
            ))}
          </ul>
        </>
      ) : null}
      <p className="dialog-note">
        關閉使用中的程式後按「重試」；「略過」會留下這個項目{remaining > 0 ? `，繼續刪除其餘 ${remaining} 個` : ""}。
      </p>
    </Dialog>
  );
}
