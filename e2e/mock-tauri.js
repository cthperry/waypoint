// 在瀏覽器裡模擬 Tauri 的 IPC 與一個記憶體中的 Windows 檔案系統，讓介面可以不靠 Rust 端直接測試。
// 由 Playwright 的 addInitScript 在 App 載入前注入；設定從 window.__MOCK_CONFIG__ 讀取。
(() => {
  const config = window.__MOCK_CONFIG__ || {};
  const HOME = "C:\\Users\\perry";
  const BIG_COUNT = config.bigCount ?? 100000;
  const BASE_TIME = new Date(2026, 10, 20, 9, 30).getTime();

  // ---- 路徑工具（Windows 風格，不分大小寫） ----
  const key = (p) => p.toLowerCase();

  function normalize(input) {
    let s = String(input).trim().replace(/^"+|"+$/g, "").trim();
    s = s.replace(/%([^%]+)%/g, (m, name) => (name.toUpperCase() === "USERPROFILE" ? HOME : m));
    if (s === "~" || s.startsWith("~\\") || s.startsWith("~/")) s = HOME + s.slice(1);
    s = s.replace(/\//g, "\\");
    const m = /^([a-zA-Z]):(.*)$/.exec(s);
    if (!m) throw `「${input}」不是有效的路徑`;
    const drive = m[1].toUpperCase() + ":";
    const parts = [];
    for (const part of m[2].split("\\")) {
      if (!part || part === ".") continue;
      if (part === "..") parts.pop();
      else parts.push(part);
    }
    return parts.length ? `${drive}\\${parts.join("\\")}` : `${drive}\\`;
  }

  function parentOf(path) {
    if (/^[A-Z]:\\$/.test(path)) return null;
    const i = path.lastIndexOf("\\");
    const head = path.slice(0, i);
    return /^[A-Z]:$/.test(head) ? head + "\\" : head;
  }

  const baseName = (path) => (/^[A-Z]:\\$/.test(path) ? path : path.slice(path.lastIndexOf("\\") + 1));
  const join = (dir, name) => (dir.endsWith("\\") ? dir + name : `${dir}\\${name}`);

  function splitExt(name) {
    const i = name.lastIndexOf(".");
    return i > 0 ? [name.slice(0, i), name.slice(i)] : [name, ""];
  }

  function crumbs(path) {
    const out = [];
    for (let p = path; p; p = parentOf(p)) out.unshift({ label: baseName(p), path: p });
    return out;
  }

  // ---- 檔案系統 ----
  // node: { name, isDir, size, modified, hidden, children?: Map<lowerName, node>, lazy?: () => void }
  const drives = new Map();
  let clock = 0;
  const mkdir = (name, extra = {}) => ({ name, isDir: true, size: null, modified: BASE_TIME + clock++ * 60000, hidden: false, children: new Map(), ...extra });
  const mkfile = (name, size = 1234, extra = {}) => ({ name, isDir: false, size, modified: BASE_TIME + clock++ * 60000, hidden: false, ...extra });

  function lookup(path) {
    const full = normalize(path);
    const [drive, ...rest] = full.split("\\").filter(Boolean);
    let node = drives.get(key(drive));
    for (const part of rest) {
      if (!node || !node.isDir) return null;
      materialize(node);
      node = node.children.get(key(part));
    }
    return node || null;
  }

  function materialize(node) {
    if (node.lazy) {
      const fill = node.lazy;
      node.lazy = null;
      fill(node);
    }
  }

  function add(dirPath, node) {
    const dir = lookup(dirPath);
    if (!dir || !dir.isDir) throw `找不到資料夾「${dirPath}」`;
    materialize(dir);
    dir.children.set(key(node.name), node);
    return node;
  }

  function mkdirp(path) {
    const full = normalize(path);
    const parts = full.split("\\").filter(Boolean);
    const driveKey = key(parts[0]);
    if (!drives.has(driveKey)) drives.set(driveKey, mkdir(parts[0] + "\\"));
    let cur = parts[0] + "\\";
    for (const part of parts.slice(1)) {
      const next = join(cur, part);
      if (!lookup(next)) add(cur, mkdir(part));
      cur = next;
    }
    return lookup(full);
  }

  function seed() {
    mkdirp("C:\\Windows\\System32");
    mkdirp("C:\\Program Files");
    mkdirp(`${HOME}\\Documents\\Reports`);
    mkdirp(`${HOME}\\Downloads`);
    mkdirp(`${HOME}\\Pictures\\2026`);
    mkdirp(`${HOME}\\Music`);
    mkdirp("D:\\Backup");

    add(`${HOME}\\Documents\\Reports`, mkfile("q1.txt", 2048));
    add(`${HOME}\\Documents\\Reports`, mkfile("q2.txt", 4096));
    for (const [n, s] of [["notes.txt", 512], ["todo.md", 300], ["budget.xlsx", 20480], ["report.txt", 1500], ["letter.docx", 30000]]) {
      add(`${HOME}\\Documents`, mkfile(n, s));
    }
    add(`${HOME}\\Documents`, mkfile("desktop.ini", 100, { hidden: true }));
    for (const [n, s] of [["setup.exe", 5 * 1024 * 1024], ["photo.jpg", 800000], ["readme.txt", 900], ["archive.zip", 3000000], ["notes.txt", 64]]) {
      add(`${HOME}\\Downloads`, mkfile(n, s));
    }
    for (let i = 1; i <= 12; i++) add(`${HOME}\\Pictures`, mkfile(`IMG_${String(i).padStart(4, "0")}.jpg`, 1000000 + i));
    add(HOME, mkfile("hello.txt", 11));
    add(HOME, mkfile("data.csv", 2500));

    // 十萬個檔案的資料夾，第一次讀取時才產生。
    add(HOME, mkdir("Big", {
      lazy: (node) => {
        for (let i = 1; i <= BIG_COUNT; i++) {
          const name = `file${String(i).padStart(6, "0")}.txt`;
          node.children.set(key(name), { name, isDir: false, size: i, modified: BASE_TIME, hidden: false });
        }
      },
    }));
  }
  seed();

  const collator = new Intl.Collator("en", { numeric: true, sensitivity: "base" });
  function listDir({ path, showHidden }) {
    const full = normalize(path);
    const node = lookup(full);
    if (!node) throw "系統找不到指定的路徑。 (os error 3)";
    if (!node.isDir) throw "這不是資料夾";
    materialize(node);
    const entries = [...node.children.values()]
      .filter((c) => showHidden || !c.hidden)
      .map((c) => ({
        name: c.name,
        path: join(full, c.name),
        isDir: c.isDir,
        isLink: false,
        hidden: c.hidden,
        size: c.isDir ? null : c.size,
        modified: c.modified,
      }))
      .sort((a, b) => (a.isDir !== b.isDir ? (a.isDir ? -1 : 1) : collator.compare(a.name, b.name)));
    // 和 Rust 端一樣回傳精簡格式：各欄位分開成陣列，路徑由資料夾路徑加名稱組成。
    return {
      path: full,
      parent: parentOf(full),
      crumbs: crumbs(full),
      archive: null,
      sep: "\\",
      names: entries.map((e) => e.name),
      flags: entries.map((e) => (e.isDir ? 1 : 0) | (e.isLink ? 2 : 0) | (e.hidden ? 4 : 0)),
      sizes: entries.map((e) => e.size),
      modified: entries.map((e) => e.modified),
    };
  }

  function clone(node) {
    const copy = { ...node };
    if (node.isDir) {
      materialize(node);
      copy.children = new Map([...node.children].map(([k, v]) => [k, clone(v)]));
    }
    return copy;
  }

  function detach(path) {
    const parent = lookup(parentOf(path));
    parent.children.delete(key(baseName(path)));
  }

  function uniqueName(dir, name, isDir) {
    if (!dir.children.has(key(name))) return name;
    const [stem, ext] = isDir ? [name, ""] : splitExt(name);
    let candidate = `${stem} - 複本${ext}`;
    for (let n = 2; dir.children.has(key(candidate)); n++) candidate = `${stem} - 複本 (${n})${ext}`;
    return candidate;
  }

  const isInside = (child, parent) => key(child) === key(parent) || key(child).startsWith(key(parent.endsWith("\\") ? parent : parent + "\\"));

  function countConflicts({ job }) {
    const dest = normalize(job.destination);
    const dir = lookup(dest);
    if (!dir) return 0;
    return job.sources.filter((s) => {
      const src = normalize(s);
      const target = join(dest, baseName(src));
      return dir.children.has(key(baseName(src))) && key(src) !== key(target);
    }).length;
  }

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  let cancelRequested = false;
  let queue = Promise.resolve();

  function runTransfer({ id, job }) {
    const run = async () => {
      cancelRequested = false;
      const outcome = { succeeded: 0, skipped: 0, errors: [], cancelled: false };
      const placed = [];
      const dest = normalize(job.destination);
      const total = job.sources.length;
      for (let done = 0; done < total; done++) {
        if (cancelRequested) {
          outcome.cancelled = true;
          break;
        }
        const src = normalize(job.sources[done]);
        const name = baseName(src);
        emit("transfer-progress", { id, progress: { done, total, current: name } });
        await sleep(state.transferDelay);
        const node = lookup(src);
        const dir = lookup(dest);
        if (!node) {
          outcome.errors.push(`${name}：來源已不存在。`);
          continue;
        }
        if (!dir || !dir.isDir) {
          outcome.errors.push(`${name}：目的地不存在。`);
          continue;
        }
        if (node.isDir && isInside(dest, src)) {
          outcome.errors.push(`${name}：不能把資料夾放進它自己裡面。`);
          continue;
        }
        const sameSpot = key(parentOf(src)) === key(dest);
        if (sameSpot && job.kind === "move") {
          outcome.skipped++;
          continue;
        }
        let targetName = name;
        let replaced = false;
        if (dir.children.has(key(name))) {
          if (sameSpot || job.policy === "keepBoth") targetName = uniqueName(dir, name, node.isDir);
          else if (job.policy === "skip") {
            outcome.skipped++;
            continue;
          } else {
            dir.children.delete(key(name));
            replaced = true;
          }
        }
        const item = job.kind === "copy" ? clone(node) : node;
        if (job.kind === "move") detach(src);
        item.name = targetName;
        dir.children.set(key(targetName), item);
        outcome.succeeded++;
        placed.push({ source: src, target: join(dest, targetName), replaced });
      }
      emit("transfer-progress", { id, progress: { done: total, total, current: null } });
      journal.recordTransfer(job.kind, placed);
      return outcome;
    };
    const result = queue.then(run);
    queue = result.catch(() => {});
    return result;
  }

  // ---- 批次改名（依 crates/core/src/rename.rs 的規則） ----
  const INVALID = /[<>:"/\\|?*\x00-\x1f]/;
  function reservedName(name) {
    const stem = name.split(".")[0].replace(/ +$/, "").toUpperCase();
    return /^(CON|PRN|AUX|NUL|COM[1-9¹²³]|LPT[1-9¹²³])$/.test(stem);
  }

  function planRename({ sources, rules }) {
    let ruleProblem = null;
    let regex = null;
    if (rules.useRegex && rules.find) {
      try {
        regex = new RegExp(rules.find, "gu");
      } catch {
        ruleProblem = "規則運算式格式不正確";
      }
    }
    // Rust regex 的 ${1}、${name} 換成 JS 的寫法。
    const replacement = rules.replace.replace(/\$\{(\d+)\}/g, "$$$1").replace(/\$\{(\w+)\}/g, "$$<$1>");
    let items = sources.map((source, i) => {
      const full = normalize(source);
      const directory = parentOf(full);
      const oldName = baseName(full);
      const node = lookup(full);
      const [rawStem, ext] = node && node.isDir ? [oldName, ""] : splitExt(oldName);
      let stem = rawStem;
      if (!ruleProblem && rules.find) stem = regex ? stem.replace(regex, replacement) : stem.split(rules.find).join(rules.replace);
      if (rules.case === "lower") stem = stem.toLowerCase();
      if (rules.case === "upper") stem = stem.toUpperCase();
      stem = `${rules.prefix}${stem}${rules.suffix}`;
      if (rules.addNumber) {
        const n = String(rules.startNumber + i).padStart(Math.max(1, rules.numberWidth), "0");
        stem = `${stem}${rules.numberSeparator}${n}`;
      }
      const problem = ruleProblem || (stem.trim() === "" ? "名稱不能空白" : null);
      return { directory, oldName, newName: stem + ext, problem };
    });

    const pk = (i, name) => key(join(i.directory, name));
    const batchOld = new Set(items.map((i) => pk(i, i.oldName)));
    const counts = new Map();
    for (const i of items) counts.set(pk(i, i.newName), (counts.get(pk(i, i.newName)) || 0) + 1);
    items = items.map((item) => {
      if (item.problem) return item;
      const name = item.newName;
      const t = name.trim();
      let problem = null;
      if (!t || t === "." || t === "..") problem = "名稱不能空白";
      else if (INVALID.test(name)) problem = "含有不允許的字元";
      else if (name.endsWith(".") || name.endsWith(" ")) problem = "名稱結尾不能是句點或空白";
      else if (reservedName(name)) problem = "是 Windows 保留的裝置名稱";
      else if (counts.get(pk(item, name)) > 1) problem = "與其他新名稱重複";
      else if (
        item.oldName !== name &&
        pk(item, item.oldName) !== pk(item, name) &&
        lookup(join(item.directory, name)) &&
        !batchOld.has(pk(item, name))
      )
        problem = "與現有項目同名";
      return { ...item, problem };
    });
    const changed = items.filter((i) => i.oldName !== i.newName).length;
    const problems = items.filter((i) => i.problem).length;
    return { items, changed, problems, canApply: changed > 0 && problems === 0 };
  }

  function executeRenames(moves) {
    const staged = moves.map(([from, to]) => {
      const node = lookup(from);
      if (!node) throw `找不到「${baseName(from)}」`;
      detach(from);
      return [node, to];
    });
    for (const [node, to] of staged) {
      const dir = lookup(parentOf(to));
      node.name = baseName(to);
      dir.children.set(key(node.name), node);
    }
  }

  function applyRename(args) {
    const plan = planRename(args);
    if (!plan.canApply) throw "改名計畫有問題或沒有變更，不能套用。";
    const applied = plan.items.filter((i) => i.oldName !== i.newName);
    executeRenames(applied.map((i) => [join(i.directory, i.oldName), join(i.directory, i.newName)]));
    journal.record(
      applied.length === 1 ? `改名「${applied[0].oldName}」→「${applied[0].newName}」` : `批次改名 ${applied.length} 個項目`,
      "rename",
      applied.map((i) => step(join(i.directory, i.oldName), join(i.directory, i.newName))),
    );
    return { applied };
  }

  // ---- 檔名規則、剪貼簿、新增資料夾、改名、刪除（依 crates/core 的行為） ----
  function nameProblem(name) {
    const t = name.trim();
    if (!t || t === "." || t === "..") return "名稱不能空白";
    if (INVALID.test(name)) return "含有不允許的字元";
    if (name.endsWith(".") || name.endsWith(" ")) return "名稱結尾不能是句點或空白";
    if (reservedName(name)) return "是 Windows 保留的裝置名稱";
    return null;
  }

  function renameItem({ path, newName }) {
    const full = normalize(path);
    const oldName = baseName(full);
    if (!lookup(full)) throw `找不到「${oldName}」，可能已被移動或刪除。`;
    if (newName === oldName) return full;
    const problem = nameProblem(newName);
    if (problem) throw newName.trim() ? `${problem}：「${newName}」` : problem;
    const target = join(parentOf(full), newName);
    if (key(target) !== key(full) && lookup(target)) throw `已有名為「${newName}」的項目。`;
    executeRenames([[full, target]]);
    journal.record(`改名「${oldName}」→「${newName}」`, "rename", [step(full, target)]);
    return target;
  }

  function createFolder({ dir }) {
    const full = normalize(dir);
    const node = lookup(full);
    if (!node || !node.isDir) throw "無法建立資料夾：目前的資料夾已不存在。";
    materialize(node);
    let name = "新增資料夾";
    for (let n = 2; node.children.has(key(name)); n++) name = `新增資料夾 (${n})`;
    add(full, mkdir(name));
    const path = join(full, name);
    journal.record(`新增資料夾「${name}」`, "newFolder", [step(path, path)]);
    return path;
  }

  function trashNode(full) {
    const node = lookup(full);
    detach(full);
    state.trash.push(full);
    state.bin.push({ path: full, node });
  }

  async function deleteToTrash({ id, paths }) {
    const out = { trashed: [], errors: [], cancelled: false };
    cancelRequested = false;
    const total = paths.length;
    for (let i = 0; i < total; i++) {
      if (cancelRequested) {
        out.cancelled = true;
        break;
      }
      const full = normalize(paths[i]);
      emit("transfer-progress", { id, progress: { done: i, total, current: baseName(full) } });
      if (state.deleteDelay) await sleep(state.deleteDelay);
      if (!lookup(full)) {
        out.errors.push(`${baseName(full)}：找不到項目`);
        continue;
      }
      trashNode(full);
      out.trashed.push(full);
    }
    emit("transfer-progress", { id, progress: { done: total, total, current: null } });
    if (out.trashed.length) journal.record(describe("刪除", out.trashed), "trash", out.trashed.map((p) => ({ from: p, to: p, stamp: null })));
    return out;
  }

  // 模擬啟動時已從存檔載入的索引（2026/12/10 14:32 建立，資料夾監看即時更新中）。
  let searchState = {
    building: false,
    loading: false,
    current: null,
    scanned: 100,
    pending: [],
    roots: [{ path: "C:\\", entries: 100, method: "walk", millis: 5, memoryMb: 1, builtAt: new Date(2026, 11, 10, 14, 32).getTime(), loaded: true, live: "watch", refreshing: false, scanned: 0 }],
    total: 100,
    changes: 0,
  };

  /** 項目底下（含自己）被鎖住的路徑。 */
  function lockedInside(full) {
    return Object.keys(state.locked).find((p) => isInside(p, full)) || null;
  }

  async function deletePermanently({ id, paths }) {
    const out = { deleted: 0, failure: null, remaining: [], cancelled: false };
    cancelRequested = false;
    const total = paths.length;
    for (let i = 0; i < total; i++) {
      if (cancelRequested) {
        out.cancelled = true;
        out.remaining = paths.slice(i);
        break;
      }
      const full = normalize(paths[i]);
      emit("transfer-progress", { id, progress: { done: i, total, current: baseName(full) } });
      if (state.deleteDelay) await sleep(state.deleteDelay);
      const locked = lockedInside(full);
      if (locked) {
        out.failure = { item: paths[i], path: locked, error: "另一個程式正在使用此檔案，程序無法存取。 (os error 32)", holders: state.locked[locked] };
        out.remaining = paths.slice(i + 1);
        break;
      }
      if (lookup(full)) {
        detach(full);
        state.purged.push(full);
      }
      out.deleted++;
    }
    emit("transfer-progress", { id, progress: { done: total, total, current: null } });
    return out;
  }

  function measureItems({ paths }) {
    const m = { files: 0, folders: 0, bytes: 0 };
    const walk = (node) => {
      if (node.isDir) {
        m.folders++;
        materialize(node);
        for (const c of node.children.values()) walk(c);
      } else {
        m.files++;
        m.bytes += node.size || 0;
      }
    };
    for (const p of paths) {
      const node = lookup(p);
      if (node) walk(node);
    }
    return m;
  }

  // ---- 復原／重做紀錄（依 crates/core/src/undo.rs） ----
  const stampOf = (path) => {
    const node = lookup(path);
    // 資料夾只確認還是資料夾（和 Rust 端相同）。
    return node ? (node.isDir ? "dir" : `${node.size}:${node.modified}`) : null;
  };
  const step = (from, to) => ({ from, to, stamp: stampOf(to) });
  const describe = (verb, paths) => (paths.length === 1 ? `${verb}「${baseName(paths[0])}」` : `${verb} ${paths.length} 個項目`);
  class Refused extends Error {
    constructor(message, dropped) {
      super(message);
      this.dropped = dropped;
    }
  }
  function moveNode(from, to) {
    const node = lookup(from);
    detach(from);
    node.name = baseName(to);
    lookup(parentOf(to)).children.set(key(node.name), node);
  }
  function unchanged(path, stamp, what) {
    const now = stampOf(path);
    if (now === null) throw new Refused(`「${baseName(path)}」已不存在`, true);
    if (now !== stamp) throw new Refused(`「${baseName(path)}」在${what}之後已被修改`, true);
  }
  function free(path, except) {
    if (lookup(path) && !except.some((p) => key(p) === key(path))) throw new Refused(`「${baseName(path)}」的位置已有同名項目`, true);
  }
  function restoreFromBin(path) {
    const i = state.bin.map((b) => key(b.path)).lastIndexOf(key(path));
    if (i < 0) throw new Refused(`在資源回收筒找不到「${baseName(path)}」，可能已被清除或還原。`, false);
    const [{ node }] = state.bin.splice(i, 1);
    lookup(parentOf(path)).children.set(key(node.name), node);
  }
  const folders = (entry) => [...new Set(entry.steps.flatMap((s) => [parentOf(s.from), parentOf(s.to)]))];

  const journal = {
    undo: [],
    redo: [],
    state() {
      return { undo: this.undo.at(-1)?.label ?? null, redo: this.redo.at(-1)?.label ?? null };
    },
    record(label, kind, steps) {
      this.undo.push({ label, kind, steps });
      this.redo = [];
    },
    recordTransfer(kind, placed) {
      if (!placed.length) return;
      const label = describe(kind === "copy" ? "複製" : "移動", placed.map((p) => p.target));
      if (placed.some((p) => p.replaced)) return this.record(label, "irreversible", []);
      this.record(label, kind, placed.map((p) => step(p.source, p.target)));
    },
    revert(e) {
      const s = e.steps;
      if (e.kind === "irreversible") throw new Refused("這次作業覆蓋了既有項目，舊的內容已無法找回", true);
      if (e.kind === "copy") {
        s.forEach((x) => unchanged(x.to, x.stamp, "複製"));
        s.forEach((x) => trashNode(x.to));
      } else if (e.kind === "move" || e.kind === "rename") {
        s.forEach((x) => unchanged(x.to, x.stamp, e.kind === "move" ? "移動" : "改名"));
        s.forEach((x) => free(x.from, s.map((o) => o.to)));
        s.forEach((x) => moveNode(x.to, x.from));
        s.forEach((x) => (x.stamp = stampOf(x.from)));
      } else if (e.kind === "newFolder") {
        unchanged(s[0].to, s[0].stamp, "建立");
        if (lookup(s[0].to).children.size) throw new Refused(`「${baseName(s[0].to)}」裡面已有內容`, true);
        detach(s[0].to);
      } else if (e.kind === "trash") {
        s.forEach((x) => free(x.from, []));
        s.forEach((x) => restoreFromBin(x.from));
        s.forEach((x) => (x.stamp = stampOf(x.from)));
      }
    },
    replay(e) {
      const s = e.steps;
      if (e.kind === "irreversible") throw new Refused("這次作業覆蓋了既有項目，舊的內容已無法找回", true);
      if (e.kind === "copy") {
        s.forEach((x) => {
          if (!lookup(x.from)) throw new Refused(`來源「${baseName(x.from)}」已不存在`, true);
          free(x.to, []);
        });
        s.forEach((x) => {
          const copy = clone(lookup(x.from));
          copy.name = baseName(x.to);
          lookup(parentOf(x.to)).children.set(key(copy.name), copy);
          x.stamp = stampOf(x.to);
        });
      } else if (e.kind === "move" || e.kind === "rename") {
        s.forEach((x) => unchanged(x.from, x.stamp, "復原"));
        s.forEach((x) => free(x.to, s.map((o) => o.from)));
        s.forEach((x) => moveNode(x.from, x.to));
        s.forEach((x) => (x.stamp = stampOf(x.to)));
      } else if (e.kind === "newFolder") {
        free(s[0].to, []);
        add(parentOf(s[0].to), mkdir(baseName(s[0].to)));
        s[0].stamp = stampOf(s[0].to);
      } else if (e.kind === "trash") {
        s.forEach((x) => unchanged(x.from, x.stamp, "還原"));
        s.forEach((x) => trashNode(x.from));
      }
    },
    step(fromStack, toStack, apply, verb) {
      const empty = verb === "復原" ? "沒有可以復原的作業" : "沒有可以重做的作業";
      const entry = fromStack.pop();
      if (!entry) return { label: null, folders: [], error: empty, state: this.state() };
      try {
        apply.call(this, entry);
        toStack.push(entry);
        return { label: entry.label, folders: folders(entry), error: null, state: this.state() };
      } catch (e) {
        if (!(e instanceof Refused)) throw e;
        if (!e.dropped) fromStack.push(entry);
        return { label: null, folders: [], error: `無法${verb}「${entry.label}」：${e.message}`, state: this.state() };
      }
    },
  };

  function searchStatus() {
    return searchState;
  }

  /** 資料夾底下所有檔案大小的總和；不存在時是 null（和索引沒涵蓋一樣）。 */
  function folderSize({ path }) {
    const node = lookup(path);
    if (!node) return null;
    if (!node.isDir) return node.size ?? 0;
    materialize(node);
    let sum = 0;
    for (const child of node.children.values()) sum += folderSize({ path: `${normalize(path)}\\${child.name}` }) ?? 0;
    return sum;
  }

  // ---- IPC 與事件 ----
  const state = {
    calls: [],
    session: config.session ?? null,
    savedSessions: [],
    opened: [],
    revealed: [],
    searchOpened: [],
    get searchRoot() {
      return searchState.roots[0];
    },
    trash: [],
    bin: [],
    purged: [],
    clipboard: null,
    // 鎖住的檔案（路徑 → 正在使用的程式），測試永久刪除失敗用。
    locked: {},
    deleteDelay: config.deleteDelay ?? 0,
    transferDelay: config.transferDelay ?? 20,
    listDelay: config.listDelay ?? 0,
  };

  const callbacks = new Map();
  let nextCallback = 1;
  const listeners = new Map();

  function emit(event, payload) {
    for (const id of [...(listeners.get(event) || [])]) {
      const cb = callbacks.get(id);
      if (cb) cb({ event, id, payload });
    }
  }

  const commands = {
    list_drives: () =>
      [...drives.keys()].sort().map((k, i) => ({
        path: `${k.toUpperCase()}\\`,
        label: i === 0 ? "系統" : "",
        kind: "fixed",
        total: 500 * 1024 ** 3,
        free: (i === 0 ? 120 : 30) * 1024 ** 3,
      })),
    default_paths: () => ({ home: HOME, downloads: `${HOME}\\Downloads` }),
    user_places: () =>
      [["desktop", "桌面", "Desktop"], ["documents", "文件", "Documents"], ["downloads", "下載", "Downloads"], ["pictures", "圖片", "Pictures"]]
        .map(([id, label, folder]) => ({ id, label, path: `${HOME}\\${folder}` }))
        .filter((p) => lookup(p.path)),
    list_dir: async (args) => {
      if (state.listDelay) await sleep(state.listDelay);
      return listDir(args);
    },
    load_session: () => state.session,
    save_session: ({ snapshot }) => {
      state.session = snapshot;
      state.savedSessions.push(snapshot);
      return null;
    },
    count_conflicts: countConflicts,
    run_transfer: runTransfer,
    cancel_transfers: () => {
      cancelRequested = true;
      return null;
    },
    plan_rename: planRename,
    apply_rename: applyRename,
    delete_to_trash: deleteToTrash,
    delete_permanently: deletePermanently,
    measure_items: measureItems,
    create_folder: createFolder,
    rename_item: renameItem,
    clipboard_write: ({ files }) => {
      state.clipboard = files;
      return null;
    },
    clipboard_read: () => state.clipboard,
    clipboard_clear_cut: ({ paths }) => {
      const c = state.clipboard;
      if (c && c.cut && JSON.stringify(c.paths) === JSON.stringify(paths)) state.clipboard = null;
      return null;
    },
    journal_state: () => journal.state(),
    undo_last: () => journal.step(journal.undo, journal.redo, journal.revert, "復原"),
    redo_last: () => journal.step(journal.redo, journal.undo, journal.replay, "重做"),
    open_item: ({ path }) => {
      state.opened.push(path);
      return null;
    },
    reveal_item: ({ path }) => {
      state.revealed.push(path);
      return null;
    },
    search_start: () => searchStatus(),
    search_status: () => searchStatus(),
    search_cancel: () => null,
    search_record_open: ({ path }) => {
      state.searchOpened.push(path);
      return null;
    },
    folder_size_from_index: folderSize,
    search_query: ({ text }) => {
      const words = String(text).toLowerCase().split(/\s+/).filter(Boolean);
      const hits = [];
      const walk = (node, path) => {
        if (!node.isDir || node.lazy) return;
        for (const child of node.children.values()) {
          const full = `${path}\\${child.name}`;
          const name = child.name.toLowerCase();
          if (words.length && words.every((w) => name.includes(w))) {
            hits.push({ name: child.name, path: full, folder: path.endsWith(":") ? `${path}\\` : path, isDir: child.isDir, hidden: !!child.hidden, size: child.isDir ? null : child.size, modified: child.modified });
          }
          walk(child, full);
        }
      };
      for (const [drive, root] of drives) walk(root, drive.toUpperCase());
      return { total: hits.length, hits: hits.slice(0, 500), millis: 1, indexed: 100, building: false, scopeIndexed: true, incomplete: false, error: null };
    },
    preview_item: ({ path }) => {
      const node = lookup(path);
      if (!node) throw `找不到：${path}`;
      const name = normalize(path).split("\\").pop();
      const base = { name, path: normalize(path), isDir: !!node.isDir, size: node.isDir ? null : node.size ?? 0, modified: null, created: null, inArchive: false };
      if (node.isDir) return { ...base, content: { kind: "folder", folders: 0, files: 0, totalSize: 0, truncated: false } };
      if (/\.(txt|md)$/i.test(name)) return { ...base, content: { kind: "text", text: `預覽內容：${name}`, encoding: "UTF-8", truncated: false } };
      return { ...base, content: { kind: "none", reason: null } };
    },
    "plugin:event|listen": ({ event, handler }) => {
      if (!listeners.has(event)) listeners.set(event, []);
      listeners.get(event).push(handler);
      return handler;
    },
    "plugin:event|unlisten": ({ event, eventId }) => {
      const list = listeners.get(event) || [];
      const i = list.indexOf(eventId);
      if (i >= 0) list.splice(i, 1);
      return null;
    },
  };

  async function invoke(cmd, args = {}) {
    // 和真的 IPC 一樣：參數與回傳值都經過 JSON。
    const plainArgs = JSON.parse(JSON.stringify(args));
    state.calls.push({ cmd, args: plainArgs });
    const handler = commands[cmd];
    if (!handler) throw `未知的指令：${cmd}`;
    await Promise.resolve();
    const result = await handler(plainArgs);
    return result === undefined ? null : JSON.parse(JSON.stringify(result));
  }

  window.__TAURI_INTERNALS__ = {
    invoke,
    transformCallback(callback, once = false) {
      const id = nextCallback++;
      callbacks.set(id, (data) => {
        if (once) callbacks.delete(id);
        return callback && callback(data);
      });
      return id;
    },
    unregisterCallback: (id) => callbacks.delete(id),
    runCallback: (id, data) => callbacks.get(id)?.(data),
    callbacks,
    convertFileSrc: (p) => p,
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: (_event, id) => callbacks.delete(id) };

  // 給測試用的後門。
  window.__mock = {
    state,
    exists: (p) => !!lookup(p),
    names: (p) => {
      const n = lookup(p);
      materialize(n);
      return [...n.children.values()].map((c) => c.name).sort(collator.compare);
    },
    addFile: (dir, name, size) => add(dir, mkfile(name, size)),
    /** 模擬其他程式修改了檔案（大小與修改時間都變）。 */
    touch: (p) => {
      const node = lookup(p);
      node.size = (node.size || 0) + 1;
      node.modified += 1000;
    },
    listenerCount: (event) => (listeners.get(event) || []).length,
    /** 模擬背景索引狀態改變（例如即時更新套用了變更）。 */
    setSearchStatus: (patch) => {
      searchState = { ...searchState, ...patch };
      emit("search-status", searchState);
    },
  };
})();
