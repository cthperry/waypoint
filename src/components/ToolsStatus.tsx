import "./compare.css";

interface Props {
  comparing: boolean;
  onToggleCompare: () => void;
  syncOn: boolean;
  onToggleSync: () => void;
  verifyCopies: boolean;
  onToggleVerify: (on: boolean) => void;
}

/** 狀態列上的雙窗格工具：資料夾比對、同步瀏覽、複製後驗證。 */
export function ToolsStatus({ comparing, onToggleCompare, syncOn, onToggleSync, verifyCopies, onToggleVerify }: Props) {
  return (
    <>
      <button
        className={`tool-toggle${comparing ? " on" : ""}`}
        aria-pressed={comparing}
        title="比對左右兩側的資料夾（Ctrl+Shift+D）"
        onClick={onToggleCompare}
      >
        比對
      </button>
      <button
        className={`tool-toggle${syncOn ? " on" : ""}`}
        aria-pressed={syncOn}
        title="同步瀏覽：進入子資料夾、上一層或上一頁時，另一側跟著走到對應的資料夾（Ctrl+Shift+S）"
        onClick={onToggleSync}
      >
        同步瀏覽：{syncOn ? "開" : "關"}
      </button>
      <label className="tool-check" title="複製完成後用 SHA-256 確認內容一致（較慢）">
        <input type="checkbox" checked={verifyCopies} onChange={(e) => onToggleVerify(e.target.checked)} />
        複製後驗證
      </label>
    </>
  );
}
