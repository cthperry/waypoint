import type { ConflictPolicy } from "../api";
import { Dialog } from "./Dialog";

interface Props {
  conflicts: number;
  destinationName: string;
  onChoose: (policy: ConflictPolicy | null) => void;
}

export function ConflictDialog({ conflicts, destinationName, onChoose }: Props) {
  return (
    <Dialog
      title="目的地已有同名項目"
      onCancel={() => onChoose(null)}
      actions={
        <>
          <button className="primary" onClick={() => onChoose("keepBoth")}>
            保留兩者
          </button>
          <button onClick={() => onChoose("overwrite")}>覆蓋</button>
          <button onClick={() => onChoose("skip")}>略過同名項目</button>
          <button onClick={() => onChoose(null)}>取消</button>
        </>
      }
    >
      <p>
        「{destinationName}」已有 {conflicts} 個同名項目。保留兩者會把新的改名為「名稱 - 複本」；覆蓋會在新內容完整複製後才取代舊的。
      </p>
    </Dialog>
  );
}
