import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { PreviewView } from "./PreviewView";

interface Props {
  path: string;
  /** 目前項目在清單中的位置，顯示用。 */
  position?: { index: number; total: number };
  onClose: () => void;
  /** ↑／↓：移到上一個或下一個項目。 */
  onMove: (delta: number) => void;
}

/** 快速預覽：蓋在整個視窗上，Space 或 Esc 關閉，↑／↓ 切換項目。 */
export function PreviewOverlay({ path, position, onClose, onMove }: Props) {
  const handlers = useRef({ onClose, onMove });
  handlers.current = { onClose, onMove };

  useEffect(() => {
    // 用擷取階段攔下按鍵，清單不會同時收到。
    const onKey = (e: KeyboardEvent) => {
      const { onClose, onMove } = handlers.current;
      if (e.key === " " || e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
        e.preventDefault();
        e.stopPropagation();
        onMove(e.key === "ArrowUp" ? -1 : 1);
      } else if (e.key === "Tab") {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  return createPortal(
    <div className="preview-overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="preview-dialog" role="dialog" aria-modal="true" aria-label="快速預覽">
        <div className="preview-dialog-bar">
          <span className="preview-hint">
            快速預覽{position ? `（${position.index + 1}/${position.total}）` : ""}・↑↓ 切換・Space 或 Esc 關閉
          </span>
          <button title="關閉（Esc）" onClick={onClose}>
            ×
          </button>
        </div>
        <PreviewView path={path} />
      </div>
    </div>,
    document.body,
  );
}
