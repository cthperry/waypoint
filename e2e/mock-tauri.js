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
    return { path: full, parent: parentOf(full), crumbs: crumbs(full), entries };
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
        if (dir.children.has(key(name))) {
          if (sameSpot || job.policy === "keepBoth") targetName = uniqueName(dir, name, node.isDir);
          else if (job.policy === "skip") {
            outcome.skipped++;
            continue;
          } else dir.children.delete(key(name));
        }
        const placed = job.kind === "copy" ? clone(node) : node;
        if (job.kind === "move") detach(src);
        placed.name = targetName;
        dir.children.set(key(targetName), placed);
        outcome.succeeded++;
      }
      emit("transfer-progress", { id, progress: { done: total, total, current: null } });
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
    return { applied };
  }

  function undoRename({ journal }) {
    executeRenames(journal.applied.map((i) => [join(i.directory, i.newName), join(i.directory, i.oldName)]));
    return null;
  }

  function deleteToTrash({ paths }) {
    const errors = [];
    for (const p of paths) {
      const full = normalize(p);
      if (!lookup(full)) {
        errors.push(`${baseName(full)}：找不到項目`);
        continue;
      }
      detach(full);
      state.trash.push(full);
    }
    return errors;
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
    undo_rename: undoRename,
    delete_to_trash: deleteToTrash,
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
    listenerCount: (event) => (listeners.get(event) || []).length,
    /** 模擬背景索引狀態改變（例如即時更新套用了變更）。 */
    setSearchStatus: (patch) => {
      searchState = { ...searchState, ...patch };
      emit("search-status", searchState);
    },
  };
})();
