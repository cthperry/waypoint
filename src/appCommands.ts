/**
 * 全部的應用程式指令（指令登錄表）。
 * 快捷鍵、窗格右鍵選單與命令面板（Ctrl+Shift+P）都從這裡取用；要加新功能只要在這裡加一筆，
 * 三個地方就會一起出現。指令一律對「作用中的窗格」（或按下右鍵的那個窗格）執行。
 */
import type { Drive, Place, Side } from "./api";
import { driveName } from "./components/DriveMenu";
import type { PaneCommand, PaneHandle, PaneInfo } from "./components/Pane";
import type { Command } from "./lib/commands";
import type { Favorite } from "./lib/favorites";

export interface CommandContext {
  tabId: number;
  side: Side;
  /** 指令作用的窗格。 */
  source: PaneHandle | undefined;
  /** 另一側的窗格。 */
  target: PaneHandle | undefined;
}

export type AppCommand = Command<CommandContext>;

export interface CommandDeps {
  tabCount: number;
  closedCount: number;
  addTab: () => void;
  closeSelectedTab: () => void;
  cycleTab: (delta: number) => void;
  selectTab: (index: number) => void;
  reopenTab: () => void;
  switchPane: (ctx: CommandContext) => void;
  toggleHidden: (ctx: CommandContext) => void;
  openSearch: () => void;
  comparing: boolean;
  toggleCompare: () => void;
  syncOn: boolean;
  toggleSync: () => void;
  verifyCopies: boolean;
  setVerifyCopies: (on: boolean) => void;
  previewPanel: boolean;
  togglePreviewPanel: () => void;
  sidebarCollapsed: boolean;
  toggleSidebar: () => void;
  openPalette: () => void;
  addFavorites: (ctx: CommandContext) => void;
  favorites: readonly Favorite[];
  places: readonly Place[];
  drives: readonly Drive[];
  navigate: (ctx: CommandContext, path: string) => void;
}

const info = (ctx: CommandContext): PaneInfo | undefined => ctx.source?.info();
const when = (test: (i: PaneInfo) => boolean) => (ctx: CommandContext) => {
  const i = info(ctx);
  return !!i && test(i);
};
const paneCommand = (command: PaneCommand) => (ctx: CommandContext) => ctx.source?.command(command);

export function buildCommands(d: CommandDeps): AppCommand[] {
  const commands: AppCommand[] = [
    // ---- 檢視 ----
    {
      id: "palette",
      title: "命令面板",
      category: "檢視",
      keys: ["Ctrl+Shift+P"],
      global: true,
      hideInPalette: true,
      run: d.openPalette,
    },
    {
      id: "view.sidebar",
      title: d.sidebarCollapsed ? "顯示側邊欄" : "隱藏側邊欄",
      category: "檢視",
      keys: ["Ctrl+B"],
      keywords: ["sidebar", "側邊欄", "我的最愛"],
      global: true,
      run: d.toggleSidebar,
    },
    {
      id: "view.hidden",
      title: "切換顯示隱藏項目",
      category: "檢視",
      keys: ["Ctrl+H"],
      keywords: ["hidden", "隱藏檔"],
      global: true,
      run: d.toggleHidden,
    },
    {
      id: "view.previewPanel",
      title: d.previewPanel ? "隱藏預覽窗格" : "顯示預覽窗格",
      category: "檢視",
      keys: ["Ctrl+P"],
      keywords: ["preview"],
      global: true,
      run: d.togglePreviewPanel,
    },
    {
      id: "view.preview",
      title: "快速預覽",
      category: "檢視",
      hintKey: "Space",
      keywords: ["preview", "quick look"],
      enabled: when((i) => i.hasCursor),
      run: (ctx) => ctx.source?.run("preview"),
    },
    { id: "view.filter", title: "篩選", category: "檢視", keys: ["Ctrl+F"], keywords: ["filter"], run: (ctx) => ctx.source?.run("filter") },
    { id: "view.switchPane", title: "切換左右窗格", category: "檢視", hintKey: "Tab", keywords: ["pane"], run: d.switchPane },

    // ---- 瀏覽 ----
    {
      id: "nav.back",
      title: "上一頁",
      category: "瀏覽",
      keys: ["Alt+ArrowLeft"],
      keywords: ["back"],
      enabled: when((i) => i.canBack),
      run: (ctx) => ctx.source?.run("back"),
    },
    {
      id: "nav.forward",
      title: "下一頁",
      category: "瀏覽",
      keys: ["Alt+ArrowRight"],
      keywords: ["forward"],
      enabled: when((i) => i.canForward),
      run: (ctx) => ctx.source?.run("forward"),
    },
    {
      id: "nav.up",
      title: "上一層",
      category: "瀏覽",
      keys: ["Alt+ArrowUp", "Backspace"],
      keywords: ["up", "parent"],
      enabled: when((i) => i.canUp),
      run: (ctx) => ctx.source?.run("up"),
    },
    { id: "nav.refresh", title: "重新整理", category: "瀏覽", keys: ["Ctrl+R"], keywords: ["refresh", "reload"], run: (ctx) => ctx.source?.run("refresh") },
    { id: "nav.path", title: "輸入路徑", category: "瀏覽", keys: ["Ctrl+L"], keywords: ["path", "location", "go"], run: (ctx) => ctx.source?.run("editPath") },
    { id: "nav.drives", title: "切換磁碟", category: "瀏覽", keys: ["Alt+F1", "Alt+F2"], keywords: ["drive"], run: (ctx) => ctx.source?.run("drives") },

    // ---- 檔案 ----
    {
      id: "file.open",
      title: "開啟",
      category: "檔案",
      hintKey: "Enter",
      keywords: ["open"],
      enabled: when((i) => i.hasSelection),
      run: (ctx) => ctx.source?.run("open"),
    },
    {
      id: "file.copy",
      title: "複製到另一側",
      category: "檔案",
      keys: ["F5"],
      keywords: ["copy"],
      enabled: when((i) => i.hasSelection),
      run: paneCommand("copy"),
    },
    {
      id: "file.move",
      title: "移動到另一側",
      category: "檔案",
      keys: ["F6"],
      keywords: ["move"],
      enabled: when((i) => i.hasSelection),
      run: paneCommand("move"),
    },
    {
      id: "file.renameOne",
      title: "改名",
      category: "檔案",
      keys: ["F2"],
      keywords: ["rename"],
      enabled: when((i) => i.singleSelection),
      run: (ctx) => ctx.source?.run("rename"),
    },
    { id: "file.rename", title: "批次改名", category: "檔案", keywords: ["rename", "batch"], run: paneCommand("rename") },
    { id: "file.newFolder", title: "新增資料夾", category: "檔案", keys: ["Ctrl+Shift+N"], keywords: ["new folder", "mkdir"], enabled: when((i) => !i.inArchive), run: paneCommand("newFolder") },
    {
      id: "file.delete",
      title: "刪除到資源回收筒",
      category: "檔案",
      keys: ["Delete"],
      keywords: ["delete", "trash", "recycle"],
      enabled: when((i) => i.hasSelection),
      run: paneCommand("delete"),
    },
    {
      id: "file.deletePermanently",
      title: "永久刪除",
      category: "檔案",
      keys: ["Shift+Delete"],
      keywords: ["delete", "permanent"],
      enabled: when((i) => i.hasSelection),
      run: paneCommand("deletePermanently"),
    },

    // ---- 編輯 ----
    { id: "edit.cut", title: "剪下", category: "編輯", keys: ["Ctrl+X"], keywords: ["cut"], enabled: when((i) => i.hasSelection), run: paneCommand("clipCut") },
    { id: "edit.copy", title: "複製", category: "編輯", keys: ["Ctrl+C"], keywords: ["copy", "clipboard"], enabled: when((i) => i.hasSelection), run: paneCommand("clipCopy") },
    { id: "edit.paste", title: "貼上", category: "編輯", keys: ["Ctrl+V"], keywords: ["paste"], enabled: when((i) => !i.inArchive), run: paneCommand("paste") },
    { id: "edit.undo", title: "復原", category: "編輯", keys: ["Ctrl+Z"], keywords: ["undo"], run: paneCommand("undo") },
    { id: "edit.redo", title: "重做", category: "編輯", keys: ["Ctrl+Y", "Ctrl+Shift+Z"], keywords: ["redo"], run: paneCommand("redo") },
    { id: "file.copyPath", title: "複製路徑", category: "檔案", keys: ["Ctrl+Shift+C"], keywords: ["copy path"], run: (ctx) => ctx.source?.run("copyPath") },
    {
      id: "file.hash",
      title: "計算 SHA-256",
      category: "檔案",
      keywords: ["hash", "checksum", "雜湊"],
      enabled: when((i) => i.hasFileSelection),
      run: paneCommand("hash"),
    },
    {
      id: "file.extract",
      title: "解壓縮到另一側",
      category: "檔案",
      keywords: ["extract", "unzip", "zip"],
      enabled: when((i) => i.selectionIsArchive),
      run: paneCommand("extract"),
    },
    { id: "file.reveal", title: "在檔案總管中顯示", category: "檔案", keywords: ["reveal", "explorer"], run: (ctx) => ctx.source?.run("reveal") },

    // ---- 選取 ----
    { id: "select.all", title: "全選", category: "選取", keys: ["Ctrl+A"], keywords: ["select all"], run: (ctx) => ctx.source?.run("selectAll") },

    // ---- 工具 ----
    { id: "tools.search", title: "搜尋整台電腦的檔名", category: "工具", keys: ["Ctrl+E"], keywords: ["search", "find", "everything"], global: true, run: d.openSearch },
    {
      id: "tools.compare",
      title: d.comparing ? "結束資料夾比對" : "資料夾比對",
      category: "工具",
      keys: ["Ctrl+Shift+D"],
      keywords: ["compare", "diff"],
      global: true,
      run: d.toggleCompare,
    },
    {
      id: "tools.sync",
      title: d.syncOn ? "關閉同步瀏覽" : "開啟同步瀏覽",
      category: "工具",
      keys: ["Ctrl+Shift+S"],
      keywords: ["sync"],
      global: true,
      run: d.toggleSync,
    },
    {
      id: "tools.verify",
      title: d.verifyCopies ? "關閉複製後驗證" : "開啟複製後驗證",
      category: "工具",
      keywords: ["verify", "sha"],
      run: () => d.setVerifyCopies(!d.verifyCopies),
    },

    // ---- 分頁 ----
    { id: "tab.new", title: "新分頁", category: "分頁", keys: ["Ctrl+T"], keywords: ["new tab"], global: true, run: d.addTab },
    {
      id: "tab.close",
      title: "關閉分頁",
      category: "分頁",
      keys: ["Ctrl+W"],
      keywords: ["close tab"],
      global: true,
      enabled: () => d.tabCount > 1,
      run: d.closeSelectedTab,
    },
    {
      id: "tab.reopen",
      title: "重新開啟關閉的分頁",
      category: "分頁",
      keys: ["Ctrl+Shift+T"],
      keywords: ["reopen", "undo close"],
      global: true,
      enabled: () => d.closedCount > 0,
      run: d.reopenTab,
    },
    { id: "tab.next", title: "下一個分頁", category: "分頁", keys: ["Ctrl+Tab"], keywords: ["next tab"], global: true, run: () => d.cycleTab(1) },
    { id: "tab.prev", title: "上一個分頁", category: "分頁", keys: ["Ctrl+Shift+Tab"], keywords: ["previous tab"], global: true, run: () => d.cycleTab(-1) },
  ];

  for (let n = 1; n <= Math.min(9, d.tabCount); n++) {
    commands.push({
      id: `tab.goto.${n}`,
      title: `切換到第 ${n} 個分頁`,
      category: "分頁",
      keys: [`Ctrl+${n}`],
      global: true,
      run: () => d.selectTab(n - 1),
    });
  }

  // ---- 我的最愛與常用位置（命令面板中可以直接打名稱前往） ----
  commands.push({
    id: "fav.add",
    title: "加入我的最愛",
    category: "我的最愛",
    keys: ["Ctrl+D"],
    keywords: ["favorite", "bookmark", "書籤"],
    global: true,
    run: d.addFavorites,
  });
  d.favorites.forEach((f, i) =>
    commands.push({
      id: `fav.go.${i}`,
      title: `前往 ${f.name}`,
      category: "我的最愛",
      keywords: [f.path],
      run: (ctx) => d.navigate(ctx, f.path),
    }),
  );
  for (const p of d.places) {
    commands.push({
      id: `place.${p.id}`,
      title: `前往 ${p.label}`,
      category: "常用位置",
      keywords: [p.id, p.path],
      run: (ctx) => d.navigate(ctx, p.path),
    });
  }
  for (const drive of d.drives) {
    commands.push({
      id: `drive.${drive.path}`,
      title: `前往 ${driveName(drive.path)}${drive.label ? `（${drive.label}）` : ""}`,
      category: "磁碟",
      keywords: [drive.path],
      run: (ctx) => d.navigate(ctx, drive.path),
    });
  }
  return commands;
}
