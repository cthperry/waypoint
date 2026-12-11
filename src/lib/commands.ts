/**
 * 指令登錄表的共用邏輯（不依賴 React，可單獨測試）：
 * 快捷鍵解析與比對、模糊搜尋與排序。
 * 每個指令有固定的 id、中文名稱、快捷鍵、enabled() 與 run()；
 * 全域快捷鍵、窗格右鍵選單與命令面板都從同一份清單取用，新增指令時三處自動出現。
 */

export interface Command<C> {
  /** 固定代號，例如 "file.copy"。 */
  id: string;
  /** 顯示在命令面板與選單上的中文名稱。 */
  title: string;
  /** 分類，命令面板中顯示在名稱前面。 */
  category: string;
  /** 快捷鍵，第一個用於顯示，例如 ["Alt+ArrowUp", "Backspace"]。 */
  keys?: string[];
  /** 只顯示、不由登錄表處理的快捷鍵（例如 Enter、Space 由清單自己處理）。 */
  hintKey?: string;
  /** 額外的搜尋關鍵字（英文、同義詞）。 */
  keywords?: string[];
  /** true：焦點在任何地方都能觸發（分頁、搜尋等）；否則只有焦點在檔案清單時才處理快捷鍵。 */
  global?: boolean;
  /** 不列在命令面板（例如開啟命令面板本身）。 */
  hideInPalette?: boolean;
  enabled?: (ctx: C) => boolean;
  run: (ctx: C) => void;
}

// ---- 快捷鍵 ----

export interface KeyLike {
  key: string;
  code?: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey?: boolean;
}

interface Chord {
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  key: string;
}

const chordCache = new Map<string, Chord>();

/** 「Ctrl+Shift+P」→ { ctrl, shift, alt, key: "p" }。按鍵名稱一律小寫。 */
export function parseChord(text: string): Chord {
  const cached = chordCache.get(text);
  if (cached) return cached;
  const parts = text.split("+");
  // 「Ctrl++」之類的寫法：最後一段是空字串時按鍵就是「+」
  const last = parts.pop() ?? "";
  const key = last === "" ? "+" : last;
  const mods = new Set(parts.map((p) => p.toLowerCase()));
  const chord = { ctrl: mods.has("ctrl"), shift: mods.has("shift"), alt: mods.has("alt"), key: key.toLowerCase() };
  chordCache.set(text, chord);
  return chord;
}

/** 這個按鍵事件是否符合快捷鍵。數字鍵另外比對實體按鍵，Shift 或輸入法改變字元時仍能對到。 */
export function matchesChord(e: KeyLike, text: string): boolean {
  const c = parseChord(text);
  if (e.ctrlKey !== c.ctrl || e.shiftKey !== c.shift || e.altKey !== c.alt || e.metaKey) return false;
  const key = e.key.toLowerCase();
  if (key === c.key) return true;
  if (/^[0-9]$/.test(c.key) && (e.code === `Digit${c.key}` || e.code === `Numpad${c.key}`)) return true;
  if (/^[a-z]$/.test(c.key) && e.code === `Key${c.key.toUpperCase()}`) return true;
  return false;
}

const KEY_LABEL: Record<string, string> = {
  arrowleft: "←",
  arrowright: "→",
  arrowup: "↑",
  arrowdown: "↓",
  delete: "Delete",
  backspace: "Backspace",
  tab: "Tab",
  enter: "Enter",
  escape: "Esc",
  " ": "Space",
  space: "Space",
};

/** 顯示用的快捷鍵文字：「Alt+ArrowUp」→「Alt+↑」。 */
export function formatChord(text: string): string {
  const c = parseChord(text);
  const key = KEY_LABEL[c.key] ?? (c.key.length === 1 ? c.key.toUpperCase() : c.key.replace(/^f(\d+)$/, "F$1"));
  return [c.ctrl && "Ctrl", c.shift && "Shift", c.alt && "Alt", key].filter(Boolean).join("+");
}

/** 指令顯示的快捷鍵（第一個綁定或只供顯示的按鍵）。 */
export function shortcutLabel(command: Pick<Command<unknown>, "keys" | "hintKey">): string | undefined {
  const first = command.keys?.[0] ?? command.hintKey;
  return first ? formatChord(first) : undefined;
}

/**
 * 找出符合按鍵的指令；onlyGlobal 時只看 global 指令。
 * 不看 enabled()：停用中的指令按快捷鍵時仍交給 run 處理（例如沒選取就按 F5 會提示「請先選取」），
 * enabled() 只影響命令面板與右鍵選單的顯示。
 */
export function findByKey<C>(commands: readonly Command<C>[], e: KeyLike, onlyGlobal = false): Command<C> | undefined {
  return commands.find((c) => (!onlyGlobal || c.global) && c.keys?.some((k) => matchesChord(e, k)));
}

// ---- 模糊搜尋 ----

export interface FuzzyMatch {
  score: number;
  /** 符合字元在文字中的位置（畫面上加粗用）。 */
  positions: number[];
}

const isBoundary = (text: string, i: number) => {
  if (i === 0) return true;
  const prev = text[i - 1];
  const cur = text[i];
  if (/[\s.:：/\\_\-（(「]/.test(prev)) return true;
  // camelCase 的大寫字母
  if (/[a-z]/.test(prev) && /[A-Z]/.test(cur)) return true;
  // 英數與中文的交界
  return /[\x00-\x7f]/.test(prev) !== /[\x00-\x7f]/.test(cur);
};

/**
 * 依序比對查詢字元（不分大小寫，忽略查詢中的空白）。全部找到才算符合。
 * 分數：連續符合、在字首或詞首符合加分，間隔越長扣分；越短的文字略為加分。
 */
export function fuzzyMatch(query: string, text: string): FuzzyMatch | null {
  const q = query.toLowerCase().replace(/\s+/g, "");
  if (!q) return { score: 0, positions: [] };
  const lower = text.toLowerCase();

  // 整段包含時直接用最好的位置，分數最高
  const direct = lower.indexOf(q);
  if (direct >= 0) {
    const positions = Array.from({ length: q.length }, (_, i) => direct + i);
    const score = 100 + q.length * 10 + (isBoundary(text, direct) ? 30 : 0) - direct - text.length * 0.1;
    return { score, positions };
  }

  const positions: number[] = [];
  let score = 0;
  let from = 0;
  let prev = -2;
  for (const ch of q) {
    // 優先找詞首的字元，找不到再找任何位置
    let at = -1;
    for (let i = from; i < lower.length; i++) {
      if (lower[i] === ch && isBoundary(text, i)) {
        at = i;
        break;
      }
    }
    const plain = lower.indexOf(ch, from);
    if (plain < 0) return null;
    // 緊接在上一個字元後面時用緊接的位置（連續比詞首重要）
    if (plain === prev + 1 || at < 0) at = plain;
    if (at === prev + 1) score += 15;
    if (isBoundary(text, at)) score += 10;
    score -= Math.min(at - from, 10);
    positions.push(at);
    prev = at;
    from = at + 1;
  }
  return { score: score - text.length * 0.1, positions };
}

export interface RankedCommand<C> {
  command: Command<C>;
  enabled: boolean;
  /** 名稱中符合的字元位置。 */
  positions: number[];
  score: number;
}

/**
 * 命令面板的清單：依查詢模糊比對名稱、分類、id 與關鍵字，可用的排在停用的前面。
 * 查詢是空的時候，最近用過的指令排最前面，其餘照登錄順序。
 */
export function rankCommands<C>(
  commands: readonly Command<C>[],
  query: string,
  ctx: C,
  recent: readonly string[] = [],
): RankedCommand<C>[] {
  const out: RankedCommand<C>[] = [];
  const q = query.trim();
  commands.forEach((command, order) => {
    if (command.hideInPalette) return;
    const enabled = command.enabled?.(ctx) ?? true;
    const recentIndex = recent.indexOf(command.id);
    if (!q) {
      const score = (recentIndex >= 0 ? 1000 - recentIndex : 0) - order * 0.001;
      out.push({ command, enabled, positions: [], score });
      return;
    }
    const title = fuzzyMatch(q, command.title);
    const full = fuzzyMatch(q, `${command.category}：${command.title}`);
    const extras = [command.id, ...(command.keywords ?? [])]
      .map((k) => fuzzyMatch(q, k))
      .filter((m): m is FuzzyMatch => m !== null)
      .map((m) => m.score - 20);
    const best = Math.max(title?.score ?? -Infinity, (full?.score ?? -Infinity) - 5, ...extras);
    if (best === -Infinity) return;
    const recentBonus = recentIndex >= 0 ? 5 - recentIndex * 0.5 : 0;
    out.push({ command, enabled, positions: title?.positions ?? [], score: best + recentBonus - order * 0.001 });
  });
  return out.sort((a, b) => Number(b.enabled) - Number(a.enabled) || b.score - a.score);
}

/** 把用過的指令放到最近清單最前面（最多 limit 個）。 */
export function pushRecent(recent: readonly string[], id: string, limit = 8): string[] {
  return [id, ...recent.filter((r) => r !== id)].slice(0, limit);
}
