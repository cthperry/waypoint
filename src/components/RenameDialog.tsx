import { useEffect, useState } from "react";
import { api, defaultRules, type RenamePlan, type RenameRules } from "../api";
import { Dialog } from "./Dialog";

interface Props {
  sources: string[];
  scopeText: string;
  onApply: (rules: RenameRules) => void;
  onCancel: () => void;
}

/** 批次改名：調整規則時即時預覽每個新名稱，有問題的項目標紅，全部沒問題才能套用。 */
export function RenameDialog({ sources, scopeText, onApply, onCancel }: Props) {
  const [rules, setRules] = useState<RenameRules>(defaultRules);
  const [plan, setPlan] = useState<RenamePlan | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    const timer = setTimeout(() => {
      api
        .planRename(sources, rules)
        .then((p) => current && (setPlan(p), setError(null)))
        .catch((e) => current && setError((e as Error).message));
    }, 120);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [sources, rules]);

  const set = <K extends keyof RenameRules>(key: K, value: RenameRules[K]) => setRules((r) => ({ ...r, [key]: value }));
  const canApply = !!plan?.canApply;

  return (
    <Dialog
      title="批次改名"
      wide
      onCancel={onCancel}
      actions={
        <>
          <span className="dialog-note">
            {plan && (plan.problems > 0 ? `${plan.problems} 個項目有問題` : `${plan.changed} 個項目會改名`)}
          </span>
          <button className="primary" disabled={!canApply} onClick={() => onApply(rules)}>
            套用
          </button>
          <button onClick={onCancel}>取消</button>
        </>
      }
    >
      <p className="muted">{scopeText}。只改主檔名，副檔名不變；改名後可以按 Ctrl+Z 復原。</p>
      <div
        className="rename-form"
        onKeyDown={(e) => {
          if (e.key === "Enter" && canApply) onApply(rules);
        }}
      >
        <label>
          尋找
          <input value={rules.find} onChange={(e) => set("find", e.target.value)} spellCheck={false} />
        </label>
        <label>
          取代為
          <input value={rules.replace} onChange={(e) => set("replace", e.target.value)} spellCheck={false} />
        </label>
        <label className="check">
          <input type="checkbox" checked={rules.useRegex} onChange={(e) => set("useRegex", e.target.checked)} />
          使用規則運算式（群組寫成 ${"{1}"}）
        </label>
        <label>
          前綴
          <input value={rules.prefix} onChange={(e) => set("prefix", e.target.value)} spellCheck={false} />
        </label>
        <label>
          後綴
          <input value={rules.suffix} onChange={(e) => set("suffix", e.target.value)} spellCheck={false} />
        </label>
        <label>
          大小寫
          <select value={rules.case} onChange={(e) => set("case", e.target.value as RenameRules["case"])}>
            <option value="keep">不變</option>
            <option value="lower">全部小寫</option>
            <option value="upper">全部大寫</option>
          </select>
        </label>
        <label className="check">
          <input type="checkbox" checked={rules.addNumber} onChange={(e) => set("addNumber", e.target.checked)} />
          加流水號
        </label>
        <div className={`number-options${rules.addNumber ? "" : " disabled"}`}>
          <label>
            起始
            <input
              type="number"
              min={0}
              value={rules.startNumber}
              disabled={!rules.addNumber}
              onChange={(e) => set("startNumber", Math.max(0, Number(e.target.value) || 0))}
            />
          </label>
          <label>
            位數
            <input
              type="number"
              min={1}
              max={10}
              value={rules.numberWidth}
              disabled={!rules.addNumber}
              onChange={(e) => set("numberWidth", Math.min(10, Math.max(1, Number(e.target.value) || 1)))}
            />
          </label>
          <label>
            分隔字元
            <input
              value={rules.numberSeparator}
              disabled={!rules.addNumber}
              onChange={(e) => set("numberSeparator", e.target.value)}
            />
          </label>
        </div>
      </div>

      {error && <p className="error">{error}</p>}
      <div className="rename-preview">
        <div className="preview-row preview-head">
          <span>原名稱</span>
          <span>新名稱</span>
        </div>
        {plan?.items.slice(0, 500).map((item) => (
          <div
            key={`${item.directory}/${item.oldName}`}
            className={`preview-row${item.problem ? " problem" : item.oldName !== item.newName ? " changed" : ""}`}
          >
            <span title={item.oldName}>{item.oldName}</span>
            <span title={item.problem ?? item.newName}>
              {item.newName}
              {item.problem && <em>（{item.problem}）</em>}
            </span>
          </div>
        ))}
        {plan && plan.items.length > 500 && <div className="muted">只顯示前 500 個，共 {plan.items.length} 個</div>}
      </div>
    </Dialog>
  );
}
