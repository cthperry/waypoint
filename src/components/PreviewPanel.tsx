import { PreviewView } from "./PreviewView";

interface Props {
  path: string | null;
  onClose: () => void;
}

/** 側邊預覽窗格（Ctrl+P）：顯示作用中窗格游標所在的項目。 */
export function PreviewPanel({ path, onClose }: Props) {
  return (
    <aside className="preview-panel" aria-label="預覽窗格">
      <div className="preview-panel-bar">
        <span>預覽</span>
        <button title="關閉預覽窗格（Ctrl+P）" onClick={onClose}>
          ×
        </button>
      </div>
      <PreviewView path={path} delay={150} />
    </aside>
  );
}
