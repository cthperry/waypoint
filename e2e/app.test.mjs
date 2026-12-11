// 介面端對端測試：在 Chromium 跑 dist/，Tauri 指令由 e2e/mock-tauri.js 的假檔案系統回應。
// 執行：npm run test:e2e（會先 build）。
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { startServer, launch, openApp } from "./harness.mjs";

const HOME = "C:\\Users\\perry";
let server;
let browser;

before(async () => {
  // E2E_URL 可指向 vite 開發伺服器（StrictMode），否則提供 dist/。
  server = process.env.E2E_URL ? { url: process.env.E2E_URL, close: async () => {} } : await startServer();
  browser = await launch();
});

after(async () => {
  await browser?.close();
  await server?.close();
});

/** 每個測試開一個新的視窗（新的假檔案系統），結束時確認沒有執行錯誤。 */
function appTest(name, fn, options = {}) {
  test(name, async () => {
    const { page, context, errors } = await openApp(browser, server.url, options);
    try {
      await fn(page);
      assert.deepEqual(errors, [], "頁面不應有 JavaScript 錯誤");
    } finally {
      await context.close();
    }
  });
}

// ---- 小工具 ----
const left = (page) => page.locator(".pane").nth(0);
const right = (page) => page.locator(".pane").nth(1);

async function eventually(check, timeout = 3000) {
  const start = Date.now();
  for (;;) {
    try {
      return await check();
    } catch (e) {
      if (Date.now() - start > timeout) throw e;
      await new Promise((r) => setTimeout(r, 25));
    }
  }
}

/** 窗格中目前畫出來的列，依畫面位置排序。 */
const rows = (pane) =>
  pane.locator(".row").evaluateAll((els) =>
    els
      .map((el) => ({
        top: parseFloat(el.style.top),
        name: el.querySelector(".col-name").firstChild ? el.querySelector(".col-name").textContent : "",
        selected: el.classList.contains("selected"),
        cursor: el.classList.contains("cursor"),
        size: el.querySelector(".col-size").textContent,
      }))
      .sort((a, b) => a.top - b.top),
  );
const names = async (pane) => (await rows(pane)).map((r) => r.name);
const selectedNames = async (pane) => (await rows(pane)).filter((r) => r.selected).map((r) => r.name);
const cursorName = async (pane) => (await rows(pane)).find((r) => r.cursor)?.name;
const panePath = (pane) => pane.locator(".crumb").allTextContents();
const row = (pane, name) => pane.locator(".row", { has: pane.page().locator(".col-name", { hasText: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`) }) }).first();

async function expectPath(pane, expected) {
  // 麵包屑的最後一段是目前資料夾；第一段是磁碟根目錄。
  const parts = expected.split("\\").filter(Boolean);
  const crumbs = [parts[0] + "\\", ...parts.slice(1)];
  await eventually(async () => assert.deepEqual(await panePath(pane), crumbs));
}

async function expectNames(pane, expected) {
  await eventually(async () => assert.deepEqual(await names(pane), expected));
}

const status = (pane) => pane.locator(".pane-status").textContent();
const job = (page) => page.locator(".statusbar .job").textContent();
const mock = (page, fn, arg) => page.evaluate(fn, arg);
const calls = (page, cmd) => mock(page, (c) => window.__mock.state.calls.filter((x) => x.cmd === c).map((x) => x.args), cmd);
const fsNames = (page, path) => mock(page, (p) => window.__mock.names(p), path);
const focusedPaneIndex = (page) =>
  page.evaluate(() => [...document.querySelectorAll(".pane .list")].indexOf(document.activeElement));

async function openFolder(page, pane, name) {
  await row(pane, name).dblclick();
  await eventually(async () => assert.equal((await panePath(pane)).at(-1), name));
}

// ---- 測試 ----

appTest("啟動：兩個窗格分別顯示家目錄與下載，左側為作用中", async (page) => {
  assert.equal(await page.locator(".pane").count(), 2);
  await expectPath(left(page), HOME);
  await expectPath(right(page), `${HOME}\\Downloads`);
  await expectNames(left(page), ["Big", "Documents", "Downloads", "Music", "Pictures", "data.csv", "hello.txt"]);
  await expectNames(right(page), ["archive.zip", "notes.txt", "photo.jpg", "readme.txt", "setup.exe"]);
  assert.match(await left(page).getAttribute("class"), /active/);
  assert.doesNotMatch(await right(page).getAttribute("class"), /active/);
  assert.equal(await focusedPaneIndex(page), 0, "左側清單應取得焦點");
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["perry"]);
  assert.equal(await status(left(page)), "7 個項目");
  // 隱藏檔不顯示
  await openFolder(page, left(page), "Documents");
  assert.ok(!(await names(left(page))).includes("desktop.ini"));
});

appTest("瀏覽：雙擊、Enter、Backspace、Alt+↑、上一頁／下一頁、麵包屑", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await expectNames(pane, ["Reports", "budget.xlsx", "letter.docx", "notes.txt", "report.txt", "todo.md"]);
  assert.equal(await focusedPaneIndex(page), 0);

  // 清單第一列是 Reports，游標在第一列，直接 Enter 進入
  await page.keyboard.press("Enter");
  await expectPath(pane, `${HOME}\\Documents\\Reports`);
  await expectNames(pane, ["q1.txt", "q2.txt"]);

  await page.keyboard.press("Backspace");
  await expectPath(pane, `${HOME}\\Documents`);
  await page.keyboard.press("Alt+ArrowUp");
  await expectPath(pane, HOME);

  // 紀錄：perry → Documents → Reports → Documents → perry
  await page.keyboard.press("Alt+ArrowLeft");
  await expectPath(pane, `${HOME}\\Documents`);
  await page.keyboard.press("Alt+ArrowLeft");
  await expectPath(pane, `${HOME}\\Documents\\Reports`);
  await page.keyboard.press("Alt+ArrowRight");
  await expectPath(pane, `${HOME}\\Documents`);

  // 工具列按鈕
  await pane.locator('button[title^="上一頁"]').click();
  await expectPath(pane, `${HOME}\\Documents\\Reports`);
  await pane.locator('button[title^="下一頁"]').click();
  await expectPath(pane, `${HOME}\\Documents`);
  await pane.locator('button[title^="上一層"]').click();
  await expectPath(pane, HOME);

  // 麵包屑：點 C:\ 到根目錄，根目錄不能再往上
  await pane.locator(".crumb", { hasText: "C:\\" }).click();
  await expectPath(pane, "C:\\");
  await expectNames(pane, ["Program Files", "Users", "Windows"]);
  assert.equal(await pane.locator('button[title^="上一層"]').isDisabled(), true);
  // 點麵包屑後鍵盤仍可操作
  await page.keyboard.press("ArrowDown");
  assert.equal(await cursorName(pane), "Users");
  await page.keyboard.press("Enter");
  await expectPath(pane, "C:\\Users");
  // 進入新資料夾後游標回到第一列
  assert.equal(await cursorName(pane), "perry");
  // 分頁標題跟著作用中窗格
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["Users"]);
});

appTest("開啟檔案：雙擊與 Enter 都會呼叫 open_item", async (page) => {
  const pane = left(page);
  await row(pane, "hello.txt").dblclick();
  await page.keyboard.press("Enter");
  await eventually(async () => assert.deepEqual(await mock(page, () => window.__mock.state.opened), [`${HOME}\\hello.txt`, `${HOME}\\hello.txt`]));
});

appTest("路徑列：Ctrl+L 輸入路徑、環境變數、錯誤路徑、Esc 取消、點空白處編輯", async (page) => {
  const pane = left(page);
  await page.keyboard.press("Control+l");
  const input = pane.locator(".path-input");
  await input.waitFor();
  assert.equal(await input.inputValue(), HOME);
  await eventually(async () => assert.equal(await page.evaluate(() => document.activeElement?.className), "path-input"));
  await input.fill("%USERPROFILE%\\Pictures");
  await input.press("Enter");
  await expectPath(pane, `${HOME}\\Pictures`);
  assert.equal(await input.count(), 0, "成功後回到麵包屑");
  assert.equal(await focusedPaneIndex(page), 0, "成功後焦點回到清單");

  await page.keyboard.press("Control+l");
  await input.fill("C:\\沒有這個資料夾");
  await input.press("Enter");
  await eventually(async () => assert.match(await status(pane), /無法開啟/));
  assert.equal(await input.count(), 1, "失敗時保留輸入框");
  await input.press("Escape");
  assert.equal(await input.count(), 0);
  await expectPath(pane, `${HOME}\\Pictures`);
  assert.equal(await focusedPaneIndex(page), 0);

  // 斜線與 .. 也可以
  const crumbsBox = await pane.locator(".crumbs").boundingBox();
  await page.mouse.click(crumbsBox.x + crumbsBox.width - 10, crumbsBox.y + 10);
  await input.fill("C:/Users/perry/Documents/../Downloads");
  await input.press("Enter");
  await expectPath(pane, `${HOME}\\Downloads`);
});

appTest("篩選：包含文字、萬用字元、Esc 清除、Ctrl+F", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await page.keyboard.press("Control+f");
  assert.equal(await page.evaluate(() => document.activeElement?.className), "filter-input");
  await page.keyboard.type("note");
  await expectNames(pane, ["notes.txt"]);
  assert.equal(await status(pane), "符合 1 個，共 6 個項目");

  await pane.locator(".filter-input").fill("*.txt");
  await expectNames(pane, ["notes.txt", "report.txt"]);
  await pane.locator(".filter-input").fill("REP*");
  await expectNames(pane, ["Reports", "report.txt"]);
  await pane.locator(".filter-input").fill("zzz");
  await eventually(async () => assert.equal(await pane.locator(".empty").textContent(), "沒有符合篩選的項目"));

  // Enter 回到清單並選取第一個符合項目
  await pane.locator(".filter-input").fill("*.md");
  await pane.locator(".filter-input").press("Enter");
  assert.equal(await focusedPaneIndex(page), 0);
  assert.deepEqual(await selectedNames(pane), ["todo.md"]);

  // 清單中按 Esc 先清掉篩選
  await page.keyboard.press("Escape");
  await expectNames(pane, ["Reports", "budget.xlsx", "letter.docx", "notes.txt", "report.txt", "todo.md"]);
  assert.equal(await pane.locator(".filter-input").inputValue(), "");

  // 換資料夾時篩選清空
  await pane.locator(".filter-input").fill("q1");
  await pane.locator(".filter-input").press("Escape");
  await pane.locator(".filter-input").fill("Rep");
  await pane.locator(".filter-input").press("Enter");
  await page.keyboard.press("Enter");
  await expectPath(pane, `${HOME}\\Documents\\Reports`);
  assert.equal(await pane.locator(".filter-input").inputValue(), "");
  await expectNames(pane, ["q1.txt", "q2.txt"]);
});

appTest("直接打字跳到相符項目", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await page.keyboard.type("le");
  assert.equal(await cursorName(pane), "letter.docx");
  assert.deepEqual(await selectedNames(pane), ["letter.docx"]);
  await page.waitForTimeout(900);
  await page.keyboard.type("to");
  assert.equal(await cursorName(pane), "todo.md");
  await page.waitForTimeout(900);
  await page.keyboard.type("REPORT.");
  assert.equal(await cursorName(pane), "report.txt");
});

appTest("選取：點選、Ctrl+點選、Shift+點選、Shift+方向鍵、Ctrl+A、Ctrl+空白鍵、Esc", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await row(pane, "budget.xlsx").click();
  assert.deepEqual(await selectedNames(pane), ["budget.xlsx"]);
  await row(pane, "notes.txt").click({ modifiers: ["Control"] });
  assert.deepEqual(await selectedNames(pane), ["budget.xlsx", "notes.txt"]);
  await row(pane, "budget.xlsx").click({ modifiers: ["Control"] });
  assert.deepEqual(await selectedNames(pane), ["notes.txt"]);
  assert.match(await status(pane), /^已選取 1 個項目（512 B），共 6 個$/);

  await row(pane, "letter.docx").click();
  await row(pane, "todo.md").click({ modifiers: ["Shift"] });
  assert.deepEqual(await selectedNames(pane), ["letter.docx", "notes.txt", "report.txt", "todo.md"]);
  await row(pane, "Reports").click({ modifiers: ["Shift"] });
  assert.deepEqual(await selectedNames(pane), ["Reports", "budget.xlsx", "letter.docx"]);

  await row(pane, "budget.xlsx").click();
  await page.keyboard.press("Shift+ArrowDown");
  await page.keyboard.press("Shift+ArrowDown");
  assert.deepEqual(await selectedNames(pane), ["budget.xlsx", "letter.docx", "notes.txt"]);
  assert.equal(await cursorName(pane), "notes.txt");
  await page.keyboard.press("Shift+ArrowUp");
  assert.deepEqual(await selectedNames(pane), ["budget.xlsx", "letter.docx"]);
  await page.keyboard.press("ArrowDown");
  assert.deepEqual(await selectedNames(pane), ["notes.txt"]);
  await page.keyboard.press("Shift+End");
  assert.deepEqual(await selectedNames(pane), ["notes.txt", "report.txt", "todo.md"]);

  await page.keyboard.press("Control+a");
  assert.equal((await selectedNames(pane)).length, 6);
  await page.keyboard.press("Escape");
  assert.deepEqual(await selectedNames(pane), []);

  // 空白鍵是快速預覽，Ctrl+空白鍵才切換選取
  await page.keyboard.press("Home");
  await page.keyboard.press("Control+Space");
  assert.deepEqual(await selectedNames(pane), []);
  await page.keyboard.press("Control+Space");
  assert.deepEqual(await selectedNames(pane), ["Reports"]);

  // 點清單空白處取消選取
  await pane.locator(".list").click({ position: { x: 300, y: 500 } });
  assert.deepEqual(await selectedNames(pane), []);
});

appTest("空白鍵快速預覽：開啟文字預覽、Esc 關閉後鍵盤仍可操作", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await row(pane, "notes.txt").click();
  await page.keyboard.press(" ");
  const dialog = page.locator(".preview-dialog");
  await dialog.waitFor();
  await dialog.getByText("預覽內容：notes.txt").waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  await page.keyboard.press("ArrowDown");
  assert.equal(await cursorName(pane), "report.txt");
});

appTest("Ctrl+E 搜尋：輸入關鍵字、Enter 跳到所在資料夾並選取、Esc 關閉", async (page) => {
  const pane = left(page);
  await page.keyboard.press("Control+e");
  const panel = page.locator(".search-panel");
  await panel.waitFor();
  await page.keyboard.type("budget");
  await panel.locator(".search-row", { hasText: "budget.xlsx" }).waitFor();
  await page.keyboard.press("Enter");
  await panel.waitFor({ state: "detached" });
  await expectPath(pane, `${HOME}\\Documents`);
  await eventually(async () => assert.deepEqual(await selectedNames(pane), ["budget.xlsx"]));

  // 跳到所在資料夾也記成常用項目。
  assert.deepEqual(await mock(page, () => window.__mock.state.searchOpened), [`${HOME}\\Documents\\budget.xlsx`]);

  await page.keyboard.press("Control+e");
  await panel.waitFor();
  await page.keyboard.press("Escape");
  await panel.waitFor({ state: "detached" });
});

appTest("搜尋面板：顯示已載入的索引，背景更新與即時變更時重新查詢", async (page) => {
  await page.keyboard.press("Control+e");
  const panel = page.locator(".search-panel");
  await panel.waitFor();
  const status = panel.locator(".search-index-status");
  await eventually(async () => assert.equal(await status.textContent(), "已載入索引（建立於 2026/12/10 14:32）・共 100 筆（C:\\）・即時更新中"));
  // 啟動時就開始索引：打開面板不必再要求建立。
  assert.equal((await calls(page, "search_start")).length, 0);

  await page.keyboard.type("budget");
  await panel.locator(".search-row", { hasText: "budget.xlsx" }).waitFor();
  const before = (await calls(page, "search_query")).length;
  await mock(page, () =>
    window.__mock.setSearchStatus({ roots: [{ ...window.__mock.state.searchRoot, refreshing: true, scanned: 4321 }] }),
  );
  await eventually(async () => assert.match(await status.textContent(), /背景更新中（已掃描 4,321 筆）$/));
  // 即時更新套用了變更（changes 增加）：同樣的關鍵字自動重新查詢。
  await mock(page, () => window.__mock.setSearchStatus({ changes: 1 }));
  await eventually(async () => assert.equal((await calls(page, "search_query")).length, before + 1));
  await page.keyboard.press("Escape");
});

appTest("切換磁碟：按鈕、Alt+F1、字母鍵跳轉、記住各磁碟最後的資料夾", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  const button = pane.locator(".drive-button");
  assert.equal((await button.textContent()).trim(), "C: ▾");
  await button.click();
  const menu = page.locator(".drive-menu");
  await menu.waitFor();
  assert.deepEqual(await menu.locator(".drive-letter").allTextContents(), ["C:", "D:"]);
  assert.match(await menu.locator(".drive-item").first().textContent(), /系統.*120 GB 可用，共 500 GB/);
  await page.keyboard.press("d");
  await menu.waitFor({ state: "detached" });
  await expectPath(pane, "D:\\");
  assert.equal((await button.textContent()).trim(), "D: ▾");

  // 回到 C: 時回到剛才的資料夾，而且鍵盤操作仍在清單上
  await pane.locator(".row").first().click();
  await page.keyboard.press("Alt+F1");
  await menu.waitFor();
  await menu.locator(".drive-item", { hasText: "C:" }).click();
  await expectPath(pane, `${HOME}\\Documents`);
  await page.keyboard.press("Home");
  assert.equal(await cursorName(pane), "Reports");

  // 再選一次目前的磁碟就回根目錄；Esc 關閉不影響選取
  await page.keyboard.press("Alt+F1");
  await menu.waitFor();
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "detached" });
  await page.keyboard.press("Alt+F1");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Enter");
  await expectPath(pane, "C:\\");
});

appTest("Tab 切換左右窗格，鍵盤操作跟著換邊", async (page) => {
  await page.keyboard.press("Tab");
  assert.match(await right(page).getAttribute("class"), /active/);
  assert.doesNotMatch(await left(page).getAttribute("class"), /active/);
  assert.equal(await focusedPaneIndex(page), 1);
  await page.keyboard.press("ArrowDown");
  assert.equal(await cursorName(right(page)), "notes.txt");
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["Downloads"]);
  await page.keyboard.press("Tab");
  assert.equal(await focusedPaneIndex(page), 0);
  assert.match(await left(page).getAttribute("class"), /active/);
  // 點另一側也會切換
  await row(right(page), "setup.exe").click();
  assert.match(await right(page).getAttribute("class"), /active/);
  assert.equal(await focusedPaneIndex(page), 1);
});

appTest("F5 複製到另一側（無衝突）並顯示進度", async (page) => {
  const pane = left(page);
  await row(pane, "hello.txt").click();
  await row(pane, "data.csv").click({ modifiers: ["Control"] });
  await page.evaluate(() => {
    window.__jobTexts = [];
    const el = document.querySelector(".statusbar .job");
    new MutationObserver(() => window.__jobTexts.push(el.textContent)).observe(el, { childList: true, characterData: true, subtree: true });
  });
  await page.keyboard.press("F5");
  await eventually(async () => assert.equal(await job(page), "已複製：成功 2"));
  const texts = await page.evaluate(() => window.__jobTexts);
  assert.ok(texts.some((t) => /^複製（1\/2）：/.test(t)), `應顯示進度，實際：${texts.join(" | ")}`);
  assert.equal(await job(page), "已複製：成功 2");
  await expectNames(right(page), ["archive.zip", "data.csv", "hello.txt", "notes.txt", "photo.jpg", "readme.txt", "setup.exe"]);
  // 來源還在，選取保留
  assert.deepEqual(await selectedNames(pane), ["data.csv", "hello.txt"]);
  assert.equal(await mock(page, () => window.__mock.listenerCount("transfer-progress")), 1);
  // 沒有選取時提示
  await page.keyboard.press("Escape");
  await page.keyboard.press("F5");
  assert.equal(await status(pane), "請先選取要複製的項目");
  // 提示訊息在重新選取後消失
  await page.keyboard.press("ArrowDown");
  await eventually(async () => assert.match(await status(pane), /^已選取 1 個項目/));
});

/** 在 Documents 選 notes.txt 後按 F5，下載資料夾已經有 notes.txt。 */
async function copyWithConflict(page) {
  const pane = left(page);
  if ((await panePath(pane)).at(-1) !== "Documents") await openFolder(page, pane, "Documents");
  await row(pane, "notes.txt").click();
  await page.keyboard.press("F5");
  const dialog = page.locator('[role="dialog"]');
  await dialog.waitFor();
  assert.equal(await dialog.locator("h2").textContent(), "目的地已有同名項目");
  assert.match(await dialog.textContent(), /「Downloads」已有 1 個同名項目/);
  return dialog;
}

appTest("F5 衝突：保留兩者、覆蓋、略過、取消", async (page) => {
  let dialog = await copyWithConflict(page);
  assert.equal(await page.evaluate(() => document.activeElement?.textContent), "保留兩者");
  // Tab 只在對話框裡循環，不會跑到後面的清單（否則 F5、Delete 會作用在清單上）
  for (let i = 0; i < 4; i++) await page.keyboard.press("Tab");
  assert.equal(await page.evaluate(() => document.activeElement?.textContent), "保留兩者");
  await page.keyboard.press("Shift+Tab");
  assert.equal(await page.evaluate(() => document.activeElement?.textContent), "取消");
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Shift+Tab");
  assert.equal(await page.evaluate(() => document.activeElement?.textContent), "保留兩者");
  await dialog.locator("button", { hasText: "保留兩者" }).click();
  await eventually(async () => assert.equal(await job(page), "已複製：成功 1"));
  await expectNames(right(page), ["archive.zip", "notes - 複本.txt", "notes.txt", "photo.jpg", "readme.txt", "setup.exe"]);
  // 對話框關閉後焦點要回到清單，鍵盤才能繼續用
  assert.equal(await focusedPaneIndex(page), 0, "選擇後焦點應回到來源清單");

  dialog = await copyWithConflict(page);
  await dialog.locator("button", { hasText: "覆蓋" }).click();
  await eventually(async () => assert.equal(await job(page), "已複製：成功 1"));
  await eventually(async () => assert.equal((await rows(right(page))).find((r) => r.name === "notes.txt").size, "512 B"));

  // 先讓下載多一個不衝突的檔案來源：選兩個，其中一個衝突
  await row(left(page), "todo.md").click({ modifiers: ["Control"] });
  await page.keyboard.press("F5");
  dialog = page.locator('[role="dialog"]');
  await dialog.waitFor();
  await dialog.locator("button", { hasText: "略過同名項目" }).click();
  await eventually(async () => assert.equal(await job(page), "已複製：成功 1，略過 1"));
  await expectNames(right(page), ["archive.zip", "notes - 複本.txt", "notes.txt", "photo.jpg", "readme.txt", "setup.exe", "todo.md"]);

  const before = (await calls(page, "run_transfer")).length;
  dialog = await copyWithConflict(page);
  await dialog.locator("button", { hasText: "取消" }).click();
  await dialog.waitFor({ state: "detached" });
  dialog = await copyWithConflict(page);
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  assert.equal((await calls(page, "run_transfer")).length, before, "取消後不應執行複製");
  assert.equal(await focusedPaneIndex(page), 0, "取消後焦點應回到來源清單");
  // 鍵盤仍可用
  await page.keyboard.press("ArrowDown");
  assert.equal(await cursorName(left(page)), "report.txt");
});

appTest("F6 移動到另一側；同一資料夾不移動", async (page) => {
  const pane = left(page);
  await row(pane, "data.csv").click();
  await page.keyboard.press("F6");
  await eventually(async () => assert.equal(await job(page), "已移動：成功 1"));
  await expectNames(pane, ["Big", "Documents", "Downloads", "Music", "Pictures", "hello.txt"]);
  await expectNames(right(page), ["archive.zip", "data.csv", "notes.txt", "photo.jpg", "readme.txt", "setup.exe"]);
  assert.deepEqual(await selectedNames(pane), [], "移走的項目不應還在選取中");
  assert.equal(await status(pane), "6 個項目");

  // 移動資料夾
  await row(pane, "Music").click();
  await page.keyboard.press("F6");
  await expectNames(right(page), ["Music", "archive.zip", "data.csv", "notes.txt", "photo.jpg", "readme.txt", "setup.exe"]);
  assert.equal(await mock(page, () => window.__mock.exists("C:\\Users\\perry\\Music")), false);

  // 右側切到同一個資料夾
  await page.keyboard.press("Tab");
  await page.keyboard.press("Backspace");
  await expectPath(right(page), HOME);
  await page.keyboard.press("Tab");
  await row(pane, "hello.txt").click();
  await page.keyboard.press("F6");
  assert.equal(await status(pane), "兩側是同一個資料夾，不需要移動");
});

appTest("F2 批次改名：即時預覽、問題標示、套用、Ctrl+Z 復原", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Pictures");
  await row(pane, "IMG_0001.jpg").click();
  await row(pane, "IMG_0003.jpg").click({ modifiers: ["Shift"] });
  await page.keyboard.press("F2");
  const dialog = page.locator('[role="dialog"]');
  await dialog.waitFor();
  assert.equal(await dialog.locator("h2").textContent(), "批次改名");
  assert.match(await dialog.textContent(), /套用到已選取的 3 個項目/);
  const field = (label) => dialog.locator("label", { hasText: label }).locator("input, select").first();
  assert.equal(await page.evaluate(() => document.activeElement === document.querySelector(".rename-form input")), true);
  const preview = () =>
    dialog.locator(".preview-row:not(.preview-head)").evaluateAll((els) =>
      els.map((e) => ({ old: e.children[0].textContent, now: e.children[1].textContent, cls: e.className })),
    );
  const applyButton = dialog.locator("button", { hasText: "套用" });

  await eventually(async () => assert.equal((await preview()).length, 3));
  assert.equal(await applyButton.isDisabled(), true, "沒有變更時不能套用");
  assert.equal(await dialog.locator(".dialog-note").textContent(), "0 個項目會改名");

  await field("尋找").fill("IMG");
  await field("取代為").fill("Trip");
  await eventually(async () =>
    assert.deepEqual(
      (await preview()).map((p) => p.now),
      ["Trip_0001.jpg", "Trip_0002.jpg", "Trip_0003.jpg"],
    ),
  );
  assert.equal(await dialog.locator(".dialog-note").textContent(), "3 個項目會改名");

  // 問題：非法字元
  await field("取代為").fill("a:b");
  await eventually(async () => assert.match((await preview())[0].now, /含有不允許的字元/));
  assert.equal(await applyButton.isDisabled(), true);
  assert.equal(await dialog.locator(".dialog-note").textContent(), "3 個項目有問題");
  // 問題：與現有項目同名
  await field("尋找").fill("0001");
  await field("取代為").fill("0004");
  await eventually(async () => assert.match((await preview())[0].now, /與現有項目同名/));
  await field("取代為").fill("");
  // 問題：重複
  await field("尋找").fill("_000\\d");
  await dialog.locator("label", { hasText: "使用規則運算式" }).locator("input").check();
  await eventually(async () => assert.match((await preview())[1].now, /與其他新名稱重複/));
  // 規則運算式錯誤
  await field("尋找").fill("(");
  await eventually(async () => assert.match((await preview())[0].now, /規則運算式格式不正確/));
  // 群組 + 流水號 + 大寫
  await field("尋找").fill("IMG_(\\d+)");
  await field("取代為").fill("pic-${1}");
  await field("大小寫").selectOption("upper");
  await dialog.locator("label", { hasText: "加流水號" }).locator("input").check();
  await field("起始").fill("7");
  await field("位數").fill("2");
  await eventually(async () =>
    assert.deepEqual(
      (await preview()).map((p) => p.now),
      ["PIC-0001_07.jpg", "PIC-0002_08.jpg", "PIC-0003_09.jpg"],
    ),
  );
  assert.equal(await applyButton.isDisabled(), false);

  await applyButton.click();
  await dialog.waitFor({ state: "detached" });
  await eventually(async () => assert.equal(await job(page), "已改名 3 個項目（Ctrl+Z 可復原）"));
  await eventually(async () => assert.deepEqual((await names(pane)).slice(0, 4), ["2026", "IMG_0004.jpg", "IMG_0005.jpg", "IMG_0006.jpg"]));
  assert.ok((await names(pane)).includes("PIC-0002_08.jpg"));
  assert.equal(await focusedPaneIndex(page), 0);
  await eventually(async () => assert.equal(await page.locator(".statusbar .undo-button").getAttribute("title"), "復原：批次改名 3 個項目（Ctrl+Z）"));

  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "已復原：批次改名 3 個項目"));
  await eventually(async () => assert.deepEqual((await names(pane)).slice(0, 4), ["2026", "IMG_0001.jpg", "IMG_0002.jpg", "IMG_0003.jpg"]));
  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "沒有可以復原的作業"));
});

appTest("F2 沒選取時套用到整個清單；Enter 套用；Esc 取消", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await page.keyboard.press("Escape");
  await page.keyboard.press("F2");
  const dialog = page.locator('[role="dialog"]');
  await dialog.waitFor();
  assert.match(await dialog.textContent(), /未選取項目，將套用到目前清單中的全部 6 個項目/);
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 0);

  await page.keyboard.press("F2");
  await dialog.waitFor();
  await page.keyboard.type("x_");
  await dialog.locator("label", { hasText: "前綴" }).locator("input").fill("old-");
  await dialog.locator("label", { hasText: "尋找" }).locator("input").fill("");
  await eventually(async () => assert.equal(await dialog.locator(".dialog-note").textContent(), "6 個項目會改名"));
  await dialog.locator("label", { hasText: "前綴" }).locator("input").press("Enter");
  await dialog.waitFor({ state: "detached" });
  await expectNames(pane, ["old-Reports", "old-budget.xlsx", "old-letter.docx", "old-notes.txt", "old-report.txt", "old-todo.md"]);
});

appTest("Delete 移到資源回收筒", async (page) => {
  const pane = left(page);
  await row(pane, "hello.txt").click();
  await row(pane, "Music").click({ modifiers: ["Control"] });
  await page.keyboard.press("Delete");
  await eventually(async () => assert.equal(await job(page), "已把 2 個項目移到資源回收筒"));
  await expectNames(pane, ["Big", "Documents", "Downloads", "Pictures", "data.csv"]);
  assert.deepEqual(await mock(page, () => window.__mock.state.trash), [`${HOME}\\Music`, `${HOME}\\hello.txt`]);
  assert.deepEqual(await selectedNames(pane), []);
  // 游標仍在範圍內，鍵盤可以繼續操作
  await page.keyboard.press("ArrowDown");
  assert.equal((await selectedNames(pane)).length, 1);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Delete");
  assert.equal(await status(pane), "請先選取要刪除的項目");
});

appTest("右鍵選單：開啟、選項動作、Esc 與點外面關閉", async (page) => {
  const pane = left(page);
  const menu = page.locator(".context-menu");
  await openFolder(page, pane, "Documents");
  await row(pane, "notes.txt").click({ button: "right" });
  await menu.waitFor();
  assert.deepEqual(await selectedNames(pane), ["notes.txt"]);
  assert.deepEqual(
    await menu.locator(".menu-item > span:first-child").allTextContents(),
    ["開啟", "快速預覽", "剪下", "複製", "貼上", "複製到另一側", "移動到另一側", "改名", "批次改名", "新增資料夾", "刪除到資源回收筒", "永久刪除", "複製路徑", "計算 SHA-256", "在檔案總管中顯示", "加入我的最愛", "重新整理"],
  );
  // 選單不超出視窗
  const box = await menu.boundingBox();
  assert.ok(box.x + box.width <= 1400 && box.y + box.height <= 820);

  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "detached" });
  assert.deepEqual(await selectedNames(pane), ["notes.txt"], "Esc 關閉選單不應取消選取");

  await row(pane, "notes.txt").click({ button: "right" });
  await menu.waitFor();
  await page.mouse.click(1000, 600);
  await menu.waitFor({ state: "detached" });

  // 開啟
  await row(pane, "notes.txt").click({ button: "right" });
  await menu.locator(".menu-item", { hasText: "開啟" }).click();
  await eventually(async () => assert.deepEqual(await mock(page, () => window.__mock.state.opened), [`${HOME}\\Documents\\notes.txt`]));
  assert.equal(await menu.count(), 0);
  assert.equal(await focusedPaneIndex(page), 0, "用選單後焦點應回到清單");
  await page.keyboard.press("ArrowDown");
  assert.equal(await cursorName(pane), "report.txt");

  // 在檔案總管中顯示
  await row(pane, "todo.md").click({ button: "right" });
  await menu.locator(".menu-item", { hasText: "在檔案總管中顯示" }).click();
  await eventually(async () => assert.deepEqual(await mock(page, () => window.__mock.state.revealed), [`${HOME}\\Documents\\todo.md`]));

  // 複製路徑
  await row(pane, "todo.md").click({ button: "right" });
  await menu.locator(".menu-item", { hasText: "複製路徑" }).click();
  await eventually(async () => assert.equal(await status(pane), "已複製路徑"));
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), `${HOME}\\Documents\\todo.md`);

  // 複製到另一側
  await row(pane, "todo.md").click({ button: "right" });
  await menu.locator(".menu-item", { hasText: "複製到另一側" }).click();
  await eventually(async () => assert.ok((await names(right(page))).includes("todo.md")));

  // 批次改名從選單開啟
  await row(pane, "letter.docx").click({ button: "right" });
  await menu.locator(".menu-item", { hasText: "批次改名" }).click();
  await page.locator('[role="dialog"]').waitFor();
  assert.match(await page.locator('[role="dialog"]').textContent(), /已選取的 1 個項目/);
  await page.keyboard.press("Escape");

  // 空白處右鍵：沒選取時停用需要選取的項目
  await page.keyboard.press("Escape");
  await pane.locator(".list").click({ button: "right", position: { x: 300, y: 500 } });
  await menu.waitFor();
  assert.equal(await menu.locator(".menu-item", { hasText: "開啟" }).isDisabled(), true);
  assert.equal(await menu.locator(".menu-item", { hasText: "刪除到資源回收筒" }).isDisabled(), true);
  await menu.locator(".menu-item", { hasText: "在檔案總管中顯示" }).click();
  await eventually(async () => assert.equal((await mock(page, () => window.__mock.state.revealed)).at(-1), `${HOME}\\Documents`));

  // 刪除
  await row(pane, "budget.xlsx").click({ button: "right" });
  await menu.locator(".menu-item", { hasText: "刪除到資源回收筒" }).click();
  await eventually(async () => assert.ok(!(await names(pane)).includes("budget.xlsx")));

  // 在右側窗格右鍵也會切換作用中窗格
  await row(right(page), "photo.jpg").click({ button: "right" });
  await menu.waitFor();
  assert.match(await right(page).getAttribute("class"), /active/);
  await page.keyboard.press("Escape");
  assert.equal(await focusedPaneIndex(page), 1);
});

appTest("分頁：Ctrl+T、Ctrl+Tab、Ctrl+W、按鈕、工作階段儲存", async (page) => {
  const tabs = page.locator(".tab");
  await page.keyboard.press("Control+t");
  await eventually(async () => assert.equal(await tabs.count(), 2));
  assert.equal(await page.locator(".tab.selected .tab-title").textContent(), "perry");
  assert.equal(await page.locator(".tab").nth(1).getAttribute("aria-selected"), "true");
  // 新分頁的窗格取得焦點
  const visibleList = () => page.evaluate(() => {
    const dual = [...document.querySelectorAll(".dual")].find((d) => d.style.display !== "none");
    return [...dual.querySelectorAll(".list")].indexOf(document.activeElement);
  });
  await eventually(async () => assert.equal(await visibleList(), 0));
  const visLeft = page.locator('.dual:not([style*="none"]) .pane').first();
  await row(visLeft, "Documents").dblclick();
  await expectPath(visLeft, `${HOME}\\Documents`);
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["perry", "Documents"]);

  await page.keyboard.press("Control+Tab");
  await eventually(async () => assert.equal(await page.locator(".tab.selected .tab-title").textContent(), "perry"));
  await eventually(async () => assert.equal(await visibleList(), 0));
  await page.keyboard.press("Control+Shift+Tab");
  await eventually(async () => assert.equal(await page.locator(".tab.selected .tab-title").textContent(), "Documents"));

  // 第三個分頁，再用按鈕
  await page.locator(".tab-add").click();
  await eventually(async () => assert.equal(await tabs.count(), 3));
  await tabs.nth(0).click();
  assert.equal(await tabs.nth(0).getAttribute("aria-selected"), "true");

  // 關閉目前之前的分頁時，選取的分頁不變
  await tabs.nth(2).click();
  await tabs.nth(1).locator(".tab-close").click();
  await eventually(async () => assert.equal(await tabs.count(), 2));
  assert.equal(await tabs.nth(1).getAttribute("aria-selected"), "true");
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["perry", "Documents"]);

  await page.keyboard.press("Control+w");
  await eventually(async () => assert.equal(await tabs.count(), 1));
  assert.equal(await tabs.nth(0).getAttribute("aria-selected"), "true");
  await eventually(async () => assert.equal(await visibleList(), 0));
  // 只剩一個分頁時不能關
  await page.keyboard.press("Control+w");
  assert.equal(await tabs.count(), 1);

  // 工作階段在變動後儲存
  await page.keyboard.press("Tab");
  await eventually(async () => {
    const saved = await mock(page, () => window.__mock.state.session);
    assert.deepEqual(saved, {
      tabs: [{ left: HOME, right: `${HOME}\\Downloads`, active: "right", leftHidden: false, rightHidden: false, leftSort: { column: "name", descending: false }, rightSort: { column: "name", descending: false } }],
      selected: 0,
      favorites: [],
      sidebar: { collapsed: false, width: 200 },
    });
  });
});

appTest(
  "還原上次的工作階段",
  async (page) => {
    assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["Documents", "Pictures"]);
    assert.equal(await page.locator(".tab").nth(1).getAttribute("aria-selected"), "true");
    const visible = page.locator('.dual:not([style*="none"]) .pane');
    await expectPath(visible.nth(0), "C:\\");
    await expectPath(visible.nth(1), `${HOME}\\Pictures`);
    assert.match(await visible.nth(1).getAttribute("class"), /active/);
    await eventually(async () =>
      assert.equal(await page.evaluate(() => document.activeElement === document.querySelectorAll('.dual:not([style*="none"]) .list')[1]), true),
    );
  },
  {
    config: {
      session: {
        tabs: [
          { left: `${HOME}\\Documents`, right: HOME, active: "left" },
          { left: "C:\\", right: `${HOME}\\Pictures`, active: "right" },
        ],
        selected: 1,
      },
    },
  },
);

// ---- 命令面板、側邊欄、分頁快捷鍵 ----
const palette = (page) => page.locator(".palette");
const paletteTitles = (page) => page.locator(".palette-item .palette-title").allTextContents();
const sidebar = (page) => page.locator(".sidebar");
const favNames = (page) => page.locator(".side-item.favorite .side-name").allTextContents();
const favItem = (page, name) => page.locator(".side-item.favorite", { has: page.locator(".side-name", { hasText: new RegExp(`^${name}$`) }) });
const savedSession = (page) => mock(page, () => window.__mock.state.session);

appTest("命令面板：Ctrl+Shift+P 開啟、模糊篩選、顯示快捷鍵、Enter 對作用中窗格執行、焦點回到清單", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await row(pane, "todo.md").click();

  await page.keyboard.press("Control+Shift+P");
  await palette(page).waitFor();
  await eventually(async () => assert.equal(await page.evaluate(() => document.activeElement?.className), "palette-input"));
  // 空白查詢時列出全部指令（不含命令面板本身），每個都有中文名稱
  const all = await paletteTitles(page);
  assert.ok(all.length > 30, `指令數量 ${all.length}`);
  assert.ok(!all.includes("命令面板"));
  const newTab = page.locator(".palette-item", { hasText: "新分頁" });
  assert.equal(await newTab.locator(".palette-key").textContent(), "Ctrl+T");
  assert.equal(await page.locator(".palette-item", { hasText: "上一層" }).locator(".palette-key").textContent(), "Alt+↑");

  // 模糊比對：「複另」對到「複製到另一側」，符合的字加粗；英文關鍵字也可以
  await page.keyboard.type("複另");
  await eventually(async () => assert.equal((await paletteTitles(page))[0], "複製到另一側"));
  assert.deepEqual(await page.locator(".palette-item.cursor .palette-hit").allTextContents(), ["複", "另"]);
  await page.locator(".palette-input").fill("move");
  await eventually(async () => assert.equal((await paletteTitles(page))[0], "移動到另一側"));
  await page.locator(".palette-input").fill("沒有這種指令xyz");
  await page.locator(".palette-empty").waitFor();

  // Enter 執行：複製到另一側，面板關閉、焦點回到左側清單
  await page.locator(".palette-input").fill("複製到另一側");
  await page.keyboard.press("Enter");
  await palette(page).waitFor({ state: "detached" });
  await eventually(async () => assert.ok((await names(right(page))).includes("todo.md")));
  assert.equal(await focusedPaneIndex(page), 0, "執行後焦點回到清單");

  // 最近用過的指令排在最前面
  await page.keyboard.press("Control+Shift+P");
  await palette(page).waitFor();
  assert.equal((await paletteTitles(page))[0], "複製到另一側");

  // 停用的指令呈灰色、Enter 不會執行
  await page.keyboard.press("Escape");
  await palette(page).waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 0, "Esc 關閉後焦點回到清單");
  await page.keyboard.press("Escape"); // 取消選取
  await eventually(async () => assert.deepEqual(await selectedNames(pane), []));
  await page.keyboard.press("Control+Shift+P");
  await page.keyboard.type("刪除到資源回收筒");
  const del = page.locator(".palette-item", { hasText: "刪除到資源回收筒" });
  assert.equal(await del.getAttribute("aria-disabled"), "true");
  await page.keyboard.press("Enter");
  assert.equal(await palette(page).count(), 1, "停用的指令不執行，面板保持開啟");
  // 再按一次 Ctrl+Shift+P 也會關閉
  await page.keyboard.press("Control+Shift+P");
  await palette(page).waitFor({ state: "detached" });

  // 對作用中的窗格執行：切到右側後執行「上一層」
  await page.keyboard.press("Tab");
  await eventually(async () => assert.equal(await focusedPaneIndex(page), 1));
  await page.keyboard.press("Control+Shift+P");
  await page.keyboard.type("上一層");
  await page.keyboard.press("Enter");
  await expectPath(right(page), HOME);
  await expectPath(pane, `${HOME}\\Documents`);
  assert.equal(await focusedPaneIndex(page), 1);

  // 用滑鼠點選項目也能執行；會開輸入框的指令讓焦點留在輸入框
  await page.keyboard.press("Control+Shift+P");
  await page.keyboard.type("輸入路徑");
  await page.locator(".palette-item", { hasText: "輸入路徑" }).click();
  await eventually(async () => assert.equal(await page.evaluate(() => document.activeElement?.className), "path-input"));
  // 路徑列打「>」改開命令面板
  await page.keyboard.type(">");
  await palette(page).waitFor();
  assert.equal(await page.locator(".palette-input").inputValue(), "");
  assert.equal(await right(page).locator(".path-input").count(), 0);
  await page.keyboard.type("前往 文件");
  await eventually(async () => assert.equal((await paletteTitles(page))[0], "前往 文件"));
  await page.keyboard.press("Enter");
  await expectPath(right(page), `${HOME}\\Documents`);
  assert.equal(await focusedPaneIndex(page), 1);

  // 點背景關閉
  await page.keyboard.press("Control+Shift+P");
  await palette(page).waitFor();
  await page.mouse.click(10, 800);
  await palette(page).waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 1);
});

appTest("我的最愛：Ctrl+D、右鍵加入、拖曳資料夾與分頁、點選前往、拖曳排序、改名、移除與復原", async (page) => {
  const pane = left(page);
  assert.equal(await sidebar(page).isVisible(), true, "側邊欄預設顯示");
  await page.locator(".side-hint").waitFor();
  // 磁碟與常用位置
  assert.deepEqual(await page.locator(".side-item.drive .side-name").allTextContents().then((t) => t.map((x) => x.slice(0, 7))), ["系統（C:）", "D:"]);
  assert.match(await page.locator(".side-item.drive").first().locator(".side-free").textContent(), /120 GB/);
  assert.deepEqual(await page.locator(".side-item.place .side-name").allTextContents(), ["文件", "下載", "圖片"]);

  // Ctrl+D：加入選取的資料夾；焦點留在清單
  await row(pane, "Documents").click();
  await page.keyboard.press("Control+d");
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents"]));
  assert.equal(await focusedPaneIndex(page), 0);
  assert.match(await job(page), /已加入我的最愛：Documents/);
  await page.keyboard.press("Control+d");
  await eventually(async () => assert.match(await job(page), /已在我的最愛中/));
  assert.deepEqual(await favNames(page), ["Documents"]);

  // 右鍵「加入我的最愛」
  await row(pane, "Pictures").click({ button: "right" });
  await page.locator(".context-menu .menu-item", { hasText: "加入我的最愛" }).click();
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents", "Pictures"]));
  assert.equal(await focusedPaneIndex(page), 0);

  // 把清單中的資料夾拖到第一個項目的上半部：放在最前面
  await row(pane, "Music").dragTo(favItem(page, "Documents"), { targetPosition: { x: 30, y: 3 } });
  await eventually(async () => assert.deepEqual(await favNames(page), ["Music", "Documents", "Pictures"]));
  // 檔案不能拖
  assert.equal(await row(pane, "hello.txt").getAttribute("draggable"), "false");

  // 把分頁拖到我的最愛的空白處：加到最後（分頁目前的資料夾）
  const favBox = await page.locator(".side-section.favorites").boundingBox();
  await page.locator(".tab").first().dragTo(page.locator(".side-section.favorites"), { targetPosition: { x: 60, y: favBox.height - 3 } });
  await eventually(async () => assert.deepEqual(await favNames(page), ["Music", "Documents", "Pictures", "perry"]));

  // 點選：在作用中的窗格開啟，焦點回到清單，目前位置會標示
  await favItem(page, "Pictures").locator(".side-link").click();
  await expectPath(pane, `${HOME}\\Pictures`);
  assert.equal(await focusedPaneIndex(page), 0);
  await eventually(async () => assert.match(await favItem(page, "Pictures").getAttribute("class"), /current/));
  // 常用位置、磁碟
  await page.locator(".side-item.place", { hasText: "下載" }).click();
  await expectPath(pane, `${HOME}\\Downloads`);
  await page.locator(".side-item.drive", { hasText: "D:" }).click();
  await expectPath(pane, "D:\\");
  assert.equal(await focusedPaneIndex(page), 0);

  // 拖曳排序：Pictures 拖到 Music 的上半部
  await favItem(page, "Pictures").dragTo(favItem(page, "Music"), { targetPosition: { x: 30, y: 3 } });
  await eventually(async () => assert.deepEqual(await favNames(page), ["Pictures", "Music", "Documents", "perry"]));
  // Music 拖到 Documents 的下半部
  await favItem(page, "Music").dragTo(favItem(page, "Documents"), { targetPosition: { x: 30, y: 24 } });
  await eventually(async () => assert.deepEqual(await favNames(page), ["Pictures", "Documents", "Music", "perry"]));
  // 右鍵「下移」
  await favItem(page, "Pictures").click({ button: "right" });
  await page.locator(".context-menu .menu-item", { hasText: "下移" }).click();
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents", "Pictures", "Music", "perry"]));
  assert.equal(await focusedPaneIndex(page), 0);

  // 改名：Enter 套用、Esc 取消，結束後焦點回到清單
  await favItem(page, "Pictures").click({ button: "right" });
  await page.locator(".context-menu .menu-item", { hasText: "重新命名" }).click();
  const input = page.locator(".side-rename");
  await eventually(async () => assert.equal(await page.evaluate(() => document.activeElement?.className), "side-rename"));
  await input.fill("相片");
  await input.press("Enter");
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents", "相片", "Music", "perry"]));
  assert.equal(await focusedPaneIndex(page), 0);
  await favItem(page, "相片").click({ button: "right" });
  await page.locator(".context-menu .menu-item", { hasText: "重新命名" }).click();
  await input.fill("不要");
  await input.press("Escape");
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents", "相片", "Music", "perry"]));
  assert.equal(await focusedPaneIndex(page), 0);

  // 移除後復原（放回原本的位置）
  await favItem(page, "相片").hover();
  await favItem(page, "相片").locator(".side-remove").click();
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents", "Music", "perry"]));
  assert.match(await page.locator(".side-undo").textContent(), /已移除「相片」/);
  assert.equal(await focusedPaneIndex(page), 0);
  await page.locator(".side-undo button", { hasText: "復原" }).click();
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents", "相片", "Music", "perry"]));
  assert.equal(await page.locator(".side-undo").count(), 0);
  assert.equal(await focusedPaneIndex(page), 0);
  // 右鍵移除
  await favItem(page, "perry").click({ button: "right" });
  await page.locator(".context-menu .menu-item", { hasText: "從我的最愛移除" }).click();
  await eventually(async () => assert.deepEqual(await favNames(page), ["Documents", "相片", "Music"]));

  // 在另一側開啟
  await favItem(page, "Music").click({ button: "right" });
  await page.locator(".context-menu .menu-item", { hasText: "在另一側開啟" }).click();
  await expectPath(right(page), `${HOME}\\Music`);
  await eventually(async () => assert.equal(await focusedPaneIndex(page), 1));

  // 存進工作階段
  await eventually(async () =>
    assert.deepEqual((await savedSession(page)).favorites, [
      { name: "Documents", path: `${HOME}\\Documents` },
      { name: "相片", path: `${HOME}\\Pictures` },
      { name: "Music", path: `${HOME}\\Music` },
    ]),
  );
  // 命令面板可以直接前往我的最愛
  await page.keyboard.press("Control+Shift+P");
  await page.keyboard.type("相片");
  await eventually(async () => assert.equal((await paletteTitles(page))[0], "前往 相片"));
  await page.keyboard.press("Enter");
  await expectPath(right(page), `${HOME}\\Pictures`);
});

appTest("Ctrl+Shift+T 重新開啟關閉的分頁、Ctrl+1…9 切換分頁", async (page) => {
  const tabs = page.locator(".tab");
  const selectedIndex = () => page.locator(".tab").evaluateAll((els) => els.findIndex((el) => el.getAttribute("aria-selected") === "true"));
  const visible = () => page.locator('.dual:not([style*="none"]) .pane');
  const visibleFocus = () =>
    page.evaluate(() => [...document.querySelectorAll('.dual:not([style*="none"]) .list')].indexOf(document.activeElement));

  // 沒有關閉過的分頁時不做事
  await page.keyboard.press("Control+Shift+T");
  assert.equal(await tabs.count(), 1);

  await page.keyboard.press("Control+t");
  await page.keyboard.press("Control+t");
  await eventually(async () => assert.equal(await tabs.count(), 3));
  // 第二個分頁：左側文件、右側圖片，右側作用中並顯示隱藏項目
  await page.keyboard.press("Control+2");
  await eventually(async () => assert.equal(await selectedIndex(), 1));
  await row(visible().nth(0), "Documents").dblclick();
  await expectPath(visible().nth(0), `${HOME}\\Documents`);
  await visible().nth(1).locator(".crumb", { hasText: "perry" }).click();
  await row(visible().nth(1), "Pictures").dblclick();
  await expectPath(visible().nth(1), `${HOME}\\Pictures`);
  await page.keyboard.press("Control+h");

  await page.keyboard.press("Control+1");
  await eventually(async () => assert.equal(await selectedIndex(), 0));
  await eventually(async () => assert.equal(await visibleFocus(), 0));
  await page.keyboard.press("Control+3");
  await eventually(async () => assert.equal(await selectedIndex(), 2));
  // 超過分頁數量的數字不做事
  await page.keyboard.press("Control+9");
  assert.equal(await selectedIndex(), 2);

  // 關閉第二個分頁再重新開啟：回到原本的位置、兩側路徑與設定都還原
  await page.keyboard.press("Control+2");
  await eventually(async () => assert.equal(await selectedIndex(), 1));
  await page.keyboard.press("Control+w");
  await eventually(async () => assert.equal(await tabs.count(), 2));
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["perry", "perry"]);
  await page.keyboard.press("Control+Shift+T");
  await eventually(async () => assert.equal(await tabs.count(), 3));
  assert.equal(await selectedIndex(), 1);
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["perry", "Pictures", "perry"]);
  await expectPath(visible().nth(0), `${HOME}\\Documents`);
  await expectPath(visible().nth(1), `${HOME}\\Pictures`);
  assert.match(await visible().nth(1).getAttribute("class"), /active/);
  await eventually(async () => assert.equal(await visibleFocus(), 1));
  await eventually(async () => assert.match(await status(visible().nth(1)), /顯示隱藏項目/));

  // 連續關閉兩個再依序還原（後關的先回來）
  await page.keyboard.press("Control+w");
  await page.keyboard.press("Control+1");
  await page.keyboard.press("Control+w");
  await eventually(async () => assert.equal(await tabs.count(), 1));
  await page.keyboard.press("Control+Shift+T");
  await eventually(async () => assert.equal(await tabs.count(), 2));
  assert.equal(await selectedIndex(), 0);
  await page.keyboard.press("Control+Shift+T");
  await eventually(async () => assert.equal(await tabs.count(), 3));
  assert.equal(await selectedIndex(), 1);
  assert.deepEqual(await page.locator(".tab .tab-title").allTextContents(), ["perry", "Pictures", "perry"]);
});

appTest("Ctrl+H 每個窗格各自顯示隱藏項目、Ctrl+B 開關側邊欄，都存入工作階段", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  assert.ok(!(await names(pane)).includes("desktop.ini"));
  await row(pane, "notes.txt").click();
  await page.keyboard.press("Control+h");
  await eventually(async () => assert.ok((await names(pane)).includes("desktop.ini")));
  assert.match(await row(pane, "desktop.ini").getAttribute("class"), /hidden-item/);
  assert.deepEqual(await selectedNames(pane), ["notes.txt"], "切換時保留選取");
  assert.match(await status(pane), /顯示隱藏項目/);
  assert.equal(await focusedPaneIndex(page), 0);
  await eventually(async () => assert.equal((await savedSession(page)).tabs[0].leftHidden, true));
  assert.equal((await savedSession(page)).tabs[0].rightHidden, false);

  // 右側窗格不受影響；切到右側再按 Ctrl+H 只影響右側
  await right(page).locator(".crumb", { hasText: "perry" }).click();
  await row(right(page), "Documents").dblclick();
  await expectPath(right(page), `${HOME}\\Documents`);
  assert.ok(!(await names(right(page))).includes("desktop.ini"));
  await right(page).locator(".list").focus();
  await page.keyboard.press("Control+h");
  await eventually(async () => assert.ok((await names(right(page))).includes("desktop.ini")));
  await page.keyboard.press("Control+h");
  await eventually(async () => assert.ok(!(await names(right(page))).includes("desktop.ini")));
  assert.ok((await names(pane)).includes("desktop.ini"));

  // Ctrl+B 收合／展開側邊欄，焦點不離開清單
  await page.keyboard.press("Control+b");
  await sidebar(page).waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 1);
  await eventually(async () => assert.equal((await savedSession(page)).sidebar.collapsed, true));
  await page.keyboard.press("Control+b");
  await sidebar(page).waitFor();
  assert.equal(await focusedPaneIndex(page), 1);
  // 分頁列的按鈕也可以，按了焦點仍在清單
  await page.locator(".sidebar-toggle").click();
  await sidebar(page).waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 1);
  // 焦點不在清單上時也能用 Ctrl+B（全域指令）
  await page.evaluate(() => document.activeElement.blur());
  await page.keyboard.press("Control+b");
  await sidebar(page).waitFor();
});

appTest(
  "還原工作階段：我的最愛、側邊欄寬度與收合、各窗格的隱藏項目設定",
  async (page) => {
    const pane = left(page);
    await expectPath(pane, `${HOME}\\Documents`);
    await eventually(async () => assert.ok((await names(pane)).includes("desktop.ini")));
    assert.deepEqual(await favNames(page), ["報告", "不存在"]);
    assert.equal(Math.round((await sidebar(page).boundingBox()).width), 260);
    // 不存在的資料夾：點了顯示原因，留在原處
    await favItem(page, "不存在").locator(".side-link").click();
    await eventually(async () => assert.match(await status(pane), /無法開啟/));
    await expectPath(pane, `${HOME}\\Documents`);
    // 拖曳邊界調整寬度
    const handle = await page.locator(".sidebar-resizer").boundingBox();
    await page.mouse.move(handle.x + 3, handle.y + 200);
    await page.mouse.down();
    await page.mouse.move(handle.x + 63, handle.y + 200, { steps: 4 });
    await page.mouse.up();
    assert.equal(Math.round((await sidebar(page).boundingBox()).width), 320);
    await eventually(async () => assert.equal((await savedSession(page)).sidebar.width, 320));
    assert.equal(await focusedPaneIndex(page), 0);
  },
  {
    config: {
      session: {
        tabs: [{ left: `${HOME}\\Documents`, right: HOME, active: "left", leftHidden: true }],
        selected: 0,
        favorites: [
          { name: "報告", path: `${HOME}\\Documents\\Reports` },
          { name: "不存在", path: "C:\\不存在的資料夾" },
        ],
        sidebar: { collapsed: false, width: 260 },
      },
    },
  },
);

appTest("滑鼠側鍵：在指標所在的窗格上一頁／下一頁", async (page) => {
  await openFolder(page, left(page), "Documents");
  await openFolder(page, left(page), "Reports");
  await right(page).locator(".crumb", { hasText: "perry" }).click();
  await expectPath(right(page), HOME);
  const button = (pane, n) =>
    pane.locator(".list").evaluate((el, n) => {
      const init = { button: n, bubbles: true, cancelable: true };
      el.dispatchEvent(new MouseEvent("mousedown", init));
      return el.dispatchEvent(new MouseEvent("mouseup", init));
    }, n);
  // 右側按「上一頁」：只有右側回到下載
  assert.equal(await button(right(page), 3), false, "側鍵的預設動作要擋掉");
  await expectPath(right(page), `${HOME}\\Downloads`);
  await expectPath(left(page), `${HOME}\\Documents\\Reports`);
  assert.match(await right(page).getAttribute("class"), /active/);
  assert.equal(await focusedPaneIndex(page), 1);
  // 左側上一頁、下一頁
  await button(left(page), 3);
  await expectPath(left(page), `${HOME}\\Documents`);
  await button(left(page), 3);
  await expectPath(left(page), HOME);
  await button(left(page), 4);
  await expectPath(left(page), `${HOME}\\Documents`);
  await expectPath(right(page), `${HOME}\\Downloads`);
  assert.equal(await focusedPaneIndex(page), 0);
});

appTest("十萬個項目：虛擬清單只畫看得到的列，捲動與 End/Home/PageDown 正常", async (page) => {
  const pane = left(page);
  const started = Date.now();
  await row(pane, "Big").dblclick();
  await eventually(async () => assert.equal(await status(pane), "100000 個項目"), 10000);
  const openMs = Date.now() - started;
  const rendered = await pane.locator(".row").count();
  assert.ok(rendered > 10 && rendered < 80, `只應畫出可見範圍的列，實際 ${rendered}`);
  assert.equal((await names(pane))[0], "file000001.txt");

  await page.keyboard.press("End");
  await eventually(async () => assert.equal(await cursorName(pane), "file100000.txt"));
  const list = pane.locator(".list");
  const geometry = () => list.evaluate((el) => ({ top: el.scrollTop, height: el.clientHeight, total: el.scrollHeight }));
  let g = await geometry();
  assert.ok(g.top + g.height >= g.total - 1, "End 應捲到最底");
  const lastBox = await row(pane, "file100000.txt").boundingBox();
  const listBox = await list.boundingBox();
  assert.ok(lastBox.y + lastBox.height <= listBox.y + listBox.height + 1, "最後一列要完整看得到");
  assert.ok((await pane.locator(".row").count()) < 80);

  await page.keyboard.press("Home");
  await eventually(async () => assert.equal(await cursorName(pane), "file000001.txt"));
  assert.equal((await geometry()).top, 0);

  await page.keyboard.press("PageDown");
  const afterPage = await cursorName(pane);
  assert.ok(afterPage > "file000010.txt", `PageDown 應往下一頁，實際 ${afterPage}`);
  await page.keyboard.press("ArrowDown");
  assert.equal(Number((await cursorName(pane)).slice(4, 10)), Number(afterPage.slice(4, 10)) + 1);

  // 滑鼠滾輪捲到中間
  await list.hover();
  await page.mouse.wheel(0, 26 * 50000);
  await eventually(async () => {
    const first = (await names(pane))[0];
    assert.ok(first > "file040000.txt", `捲動後應畫出中段的列，實際 ${first}`);
  });
  assert.ok((await pane.locator(".row").count()) < 80);

  // 篩選十萬筆
  await pane.locator(".filter-input").fill("*99999*");
  await expectNames(pane, ["file099999.txt"]);
  await pane.locator(".filter-input").press("Escape");
  await eventually(async () => assert.match(await status(pane), /共 100000 個$/));

  await page.keyboard.press("Control+a");
  await eventually(async () => assert.match(await status(pane), /^已選取 100000 個項目/));
  console.log(`  開啟十萬個項目的資料夾：${openMs} ms`);
});

test("版面：有捲軸時標題列與清單欄位對齊、分頁列沒有多餘捲軸、深淺色原生元件", async () => {
  const withScrollbars = await launch({ scrollbars: true });
  try {
    for (const colorScheme of ["light", "dark"]) {
      const { page, context, errors } = await openApp(withScrollbars, server.url, { colorScheme });
      await row(left(page), "Big").dblclick();
      await row(left(page), "file000001.txt").waitFor();
      const layout = await page.evaluate(() => {
        const pane = document.querySelector(".pane");
        const list = pane.querySelector(".list");
        const right = (el) => Math.round(el.getBoundingClientRect().right);
        const tabbar = document.querySelector(".tabbar");
        return {
          scrollbar: list.offsetWidth - list.clientWidth,
          header: right(pane.querySelector(".list-header .col-size")),
          row: right(pane.querySelector(".row .col-size")),
          tabbarScrollbar: tabbar.offsetWidth - tabbar.clientWidth,
          scheme: getComputedStyle(document.documentElement).colorScheme,
          bodyOverflow: document.documentElement.scrollHeight - innerHeight,
        };
      });
      assert.ok(layout.scrollbar > 0, "這個測試需要看得到的捲軸");
      assert.equal(layout.header, layout.row, "大小欄應與標題對齊");
      assert.equal(layout.tabbarScrollbar, 0, "分頁列不應出現垂直捲軸");
      assert.equal(layout.scheme, "light dark");
      assert.equal(layout.bodyOverflow, 0, "整個視窗不應捲動");
      // 批次改名的輸入框不超出對話框
      await page.keyboard.press("F2");
      const dialog = page.locator('[role="dialog"]');
      await dialog.waitFor();
      const outside = await dialog.evaluate((d) => {
        const box = d.getBoundingClientRect();
        return [...d.querySelectorAll("input, select")].filter((el) => el.getBoundingClientRect().right > box.right + 0.5).length;
      });
      assert.equal(outside, 0, "批次改名的輸入框不應超出對話框");
      assert.deepEqual(errors, []);
      await context.close();
    }
  } finally {
    await withScrollbars.close();
  }
});

appTest("剪貼簿：Ctrl+C／Ctrl+X／Ctrl+V 在兩側之間複製與移動，剪下的項目半透明", async (page) => {
  const l = left(page);
  const r = right(page);
  const clipboard = () => mock(page, () => window.__mock.state.clipboard);

  await row(l, "hello.txt").click();
  await page.keyboard.press("Control+c");
  await eventually(async () => assert.equal(await job(page), "已複製「hello.txt」，到目的地按 Ctrl+V 貼上"));
  assert.deepEqual(await clipboard(), { paths: [`${HOME}\\hello.txt`], cut: false });
  assert.doesNotMatch(await row(l, "hello.txt").getAttribute("class"), /\bcut\b/);

  // 到右側貼上：沿用複製作業（進度、結果）
  await row(r, "notes.txt").click();
  await page.keyboard.press("Control+v");
  await eventually(async () => assert.ok((await names(r)).includes("hello.txt")));
  await eventually(async () => assert.equal(await job(page), "已複製：成功 1"));
  assert.ok((await names(l)).includes("hello.txt"), "複製不影響來源");
  assert.equal(await focusedPaneIndex(page), 1);
  assert.deepEqual((await calls(page, "run_transfer")).at(-1).job.kind, "copy");

  // 剪下：項目變半透明，貼上後移走並清空剪貼簿
  await row(l, "data.csv").click();
  await page.keyboard.press("Control+x");
  await eventually(async () => assert.match(await row(l, "data.csv").getAttribute("class"), /\bcut\b/));
  assert.deepEqual(await clipboard(), { paths: [`${HOME}\\data.csv`], cut: true });
  await row(r, "notes.txt").click();
  await page.keyboard.press("Control+v");
  await eventually(async () => assert.ok((await names(r)).includes("data.csv")));
  await expectNames(l, ["Big", "Documents", "Downloads", "Music", "Pictures", "hello.txt"]);
  assert.equal(await clipboard(), null, "剪下的項目貼上後清空剪貼簿");
  assert.equal(await page.locator(".row.cut").count(), 0);

  await page.keyboard.press("Control+v");
  await eventually(async () => assert.equal(await status(r), "剪貼簿裡沒有檔案"));

  // 檔案總管放到剪貼簿的檔案（模擬）：同名時沿用衝突對話框
  await mock(page, (h) => (window.__mock.state.clipboard = { paths: [`${h}\\hello.txt`], cut: false }), HOME);
  await page.keyboard.press("Control+v");
  const dialog = page.locator('[role="dialog"]');
  await dialog.waitFor();
  await dialog.locator("button", { hasText: "保留兩者" }).click();
  await eventually(async () => assert.ok((await names(r)).includes("hello - 複本.txt")));
  assert.equal(await focusedPaneIndex(page), 1, "對話框關閉後焦點回到清單");

  // 剪下後被別的程式換掉剪貼簿：回到視窗時取消半透明
  await row(l, "hello.txt").click();
  await page.keyboard.press("Control+x");
  await eventually(async () => assert.equal(await page.locator(".row.cut").count(), 1));
  await mock(page, () => (window.__mock.state.clipboard = null));
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await eventually(async () => assert.equal(await page.locator(".row.cut").count(), 0));
});

appTest("Ctrl+Shift+N 新增資料夾並直接改名；F2 只選一個項目時在清單上改名", async (page) => {
  const pane = left(page);
  const input = pane.locator(".rename-input");
  const inputFocused = () => input.evaluate((el) => document.activeElement === el);
  await openFolder(page, pane, "Music");

  await page.keyboard.press("Control+Shift+N");
  await input.waitFor();
  assert.equal(await input.inputValue(), "新增資料夾");
  assert.ok(await inputFocused());
  assert.deepEqual(await input.evaluate((el) => [el.selectionStart, el.selectionEnd]), [0, 5], "整個名稱預先選取");
  await page.keyboard.type("專案");
  await page.keyboard.press("Enter");
  await input.waitFor({ state: "detached" });
  await expectNames(pane, ["專案"]);
  assert.deepEqual(await selectedNames(pane), ["專案"]);
  assert.equal(await focusedPaneIndex(page), 0, "改完名稱焦點回到清單");

  // Esc 保留預設名稱；下一個是「新增資料夾 (2)」
  await page.keyboard.press("Control+Shift+N");
  await input.waitFor();
  await page.keyboard.press("Escape");
  await input.waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 0);
  await page.keyboard.press("Control+Shift+N");
  await input.waitFor();
  assert.equal(await input.inputValue(), "新增資料夾 (2)");
  await page.keyboard.press("Escape");
  assert.deepEqual(await fsNames(page, `${HOME}\\Music`), ["新增資料夾", "新增資料夾 (2)", "專案"].sort(new Intl.Collator("en", { numeric: true, sensitivity: "base" }).compare));

  // F2：檔案只預先選取主檔名
  await page.keyboard.press("Backspace");
  await expectPath(pane, HOME);
  await row(pane, "hello.txt").click();
  await page.keyboard.press("F2");
  await input.waitFor();
  assert.deepEqual(await input.evaluate((el) => [el.selectionStart, el.selectionEnd]), [0, 5]);
  await page.keyboard.type("a?b");
  await page.keyboard.press("Enter");
  await eventually(async () => assert.equal(await status(pane), "含有不允許的字元：「a?b.txt」"));
  assert.ok(await inputFocused(), "名稱有問題時留在輸入框");
  await input.fill("con.txt");
  await page.keyboard.press("Enter");
  await eventually(async () => assert.equal(await status(pane), "是 Windows 保留的裝置名稱：「con.txt」"));
  await input.fill("data.csv");
  await page.keyboard.press("Enter");
  await eventually(async () => assert.equal(await status(pane), "已有名為「data.csv」的項目。"));
  await input.fill("greeting.txt");
  await page.keyboard.press("Enter");
  await input.waitFor({ state: "detached" });
  await eventually(async () => assert.ok((await names(pane)).includes("greeting.txt")));
  assert.deepEqual(await selectedNames(pane), ["greeting.txt"]);
  assert.equal(await focusedPaneIndex(page), 0);
  assert.equal(await job(page), "已改名為「greeting.txt」（Ctrl+Z 可復原）");

  // Esc 不改名
  await page.keyboard.press("F2");
  await input.waitFor();
  await input.fill("other.txt");
  await page.keyboard.press("Escape");
  await input.waitFor({ state: "detached" });
  assert.ok((await names(pane)).includes("greeting.txt"));
  assert.equal(await focusedPaneIndex(page), 0);

  // 多選時 F2 開批次改名
  await row(pane, "data.csv").click({ modifiers: ["Control"] });
  await page.keyboard.press("F2");
  const dialog = page.locator('[role="dialog"]');
  await dialog.waitFor();
  assert.equal(await dialog.locator("h2").textContent(), "批次改名");
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 0);
});

appTest("Shift+Delete 永久刪除：確認數量與大小，鎖住的檔案顯示使用中的程式，可重試或略過", async (page) => {
  const pane = left(page);
  await openFolder(page, pane, "Documents");
  await mock(page, (p) => (window.__mock.state.locked[p] = [{ pid: 4242, name: "Microsoft Word" }]), `${HOME}\\Documents\\letter.docx`);
  await row(pane, "Reports").click();
  await row(pane, "notes.txt").click({ modifiers: ["Shift"] });
  assert.deepEqual(await selectedNames(pane), ["Reports", "budget.xlsx", "letter.docx", "notes.txt"]);

  await page.keyboard.press("Shift+Delete");
  const dialog = page.locator('[role="dialog"]');
  await dialog.waitFor();
  assert.equal(await dialog.locator("h2").textContent(), "永久刪除");
  assert.match(await dialog.textContent(), /確定要永久刪除這 4 個項目嗎/);
  await eventually(async () => assert.equal(await dialog.locator(".delete-measure").textContent(), "共 5 個檔案、1 個資料夾，合計 55.8 KB"));
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "取消", "預設焦點在「取消」");

  // Esc 取消，什麼都沒刪
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  assert.equal(await focusedPaneIndex(page), 0);
  assert.equal((await calls(page, "delete_permanently")).length, 0);

  await page.keyboard.press("Shift+Delete");
  await dialog.waitFor();
  await dialog.locator("button", { hasText: "永久刪除" }).click();
  await eventually(async () => assert.equal(await dialog.locator("h2").textContent(), "無法刪除"));
  const text = await dialog.textContent();
  assert.match(text, /無法刪除「letter\.docx」/);
  assert.match(text, /Microsoft Word（PID 4242）/);
  assert.match(text, /繼續刪除其餘 1 個/);

  // 重試：仍被鎖住
  await dialog.locator("button", { hasText: "重試" }).click();
  await eventually(async () => assert.equal((await calls(page, "delete_permanently")).length, 2));
  await eventually(async () => assert.equal(await dialog.locator("h2").textContent(), "無法刪除"));
  assert.deepEqual((await calls(page, "delete_permanently"))[1].paths, [`${HOME}\\Documents\\letter.docx`, `${HOME}\\Documents\\notes.txt`]);

  // 略過：繼續刪其餘的
  await dialog.locator("button", { hasText: "略過" }).click();
  await dialog.waitFor({ state: "detached" });
  await eventually(async () => assert.equal(await job(page), "已永久刪除 3 個項目，略過 1 個"));
  await expectNames(pane, ["letter.docx", "report.txt", "todo.md"]);
  assert.deepEqual(await mock(page, () => window.__mock.state.trash), [], "永久刪除不經過資源回收筒");
  assert.equal(await focusedPaneIndex(page), 0);
  assert.equal(await page.locator(".statusbar .undo-button").count(), 0, "永久刪除不能復原");
});

appTest("復原／重做：複製、移動、新增資料夾、改名、刪除；檔案被改過就拒絕", async (page) => {
  const l = left(page);
  const r = right(page);
  const undoTitle = () => page.locator(".statusbar .undo-button").getAttribute("title");

  // 複製：復原會把複本移到資源回收筒
  await row(l, "hello.txt").click();
  await page.keyboard.press("F5");
  await eventually(async () => assert.ok((await names(r)).includes("hello.txt")));
  await eventually(async () => assert.equal(await undoTitle(), "復原：複製「hello.txt」（Ctrl+Z）"));
  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "已復原：複製「hello.txt」"));
  await eventually(async () => assert.ok(!(await names(r)).includes("hello.txt")));
  assert.ok((await names(l)).includes("hello.txt"));
  assert.deepEqual(await mock(page, () => window.__mock.state.trash), [`${HOME}\\Downloads\\hello.txt`]);
  await page.keyboard.press("Control+y");
  await eventually(async () => assert.equal(await job(page), "已重做：複製「hello.txt」"));
  await eventually(async () => assert.ok((await names(r)).includes("hello.txt")));

  // 複本被改過：拒絕復原，檔案保留
  await mock(page, (p) => window.__mock.touch(p), `${HOME}\\Downloads\\hello.txt`);
  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "無法復原「複製「hello.txt」」：「hello.txt」在複製之後已被修改"));
  assert.ok((await names(r)).includes("hello.txt"));
  assert.equal(await page.locator(".statusbar .undo-button").count(), 0);

  // 移動：復原搬回原處，Ctrl+Shift+Z 重做
  await row(l, "data.csv").click();
  await page.keyboard.press("F6");
  await eventually(async () => assert.ok((await names(r)).includes("data.csv")));
  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "已復原：移動「data.csv」"));
  await eventually(async () => assert.ok((await names(l)).includes("data.csv")));
  assert.ok(!(await names(r)).includes("data.csv"));
  await page.keyboard.press("Control+Shift+Z");
  await eventually(async () => assert.equal(await job(page), "已重做：移動「data.csv」"));
  await eventually(async () => assert.ok(!(await names(l)).includes("data.csv")));
  await page.locator(".statusbar .undo-button").click();
  await eventually(async () => assert.ok((await names(l)).includes("data.csv")));

  // 新增資料夾＋改名：一步一步復原
  await l.locator(".list").focus();
  await page.keyboard.press("Control+Shift+N");
  const input = l.locator(".rename-input");
  await input.waitFor();
  await page.keyboard.type("相簿");
  await page.keyboard.press("Enter");
  await input.waitFor({ state: "detached" });
  await eventually(async () => assert.ok((await names(l)).includes("相簿")));
  await eventually(async () => assert.equal(await undoTitle(), "復原：改名「新增資料夾」→「相簿」（Ctrl+Z）"));
  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "已復原：改名「新增資料夾」→「相簿」"));
  await eventually(async () => assert.ok((await names(l)).includes("新增資料夾")));
  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "已復原：新增資料夾「新增資料夾」"));
  await eventually(async () => assert.ok(!(await names(l)).includes("新增資料夾")));
  await page.locator(".statusbar .redo-button").click();
  await eventually(async () => assert.ok((await names(l)).includes("新增資料夾")));
  await page.keyboard.press("Control+y");
  await eventually(async () => assert.ok((await names(l)).includes("相簿")));
  assert.equal(await page.locator(".statusbar .redo-button").count(), 0);

  // 刪除到資源回收筒：復原從回收筒還原
  await row(l, "相簿").click();
  await page.keyboard.press("Delete");
  await eventually(async () => assert.ok(!(await names(l)).includes("相簿")));
  await page.keyboard.press("Control+z");
  await eventually(async () => assert.equal(await job(page), "已復原：刪除「相簿」"));
  await eventually(async () => assert.ok((await names(l)).includes("相簿")));
  assert.equal(await focusedPaneIndex(page), 0);
});

appTest("欄位排序：點標題排序、再點反轉、資料夾一律在前、記在工作階段", async (page) => {
  const l = left(page);
  const r = right(page);
  const header = (pane, label) => pane.locator(".list-header button", { hasText: label });

  await row(r, "photo.jpg").click();
  await header(r, "大小").click();
  await expectNames(r, ["setup.exe", "archive.zip", "photo.jpg", "readme.txt", "notes.txt"]);
  assert.equal(await header(r, "大小").getAttribute("aria-sort"), "descending");
  assert.equal(await header(r, "名稱").getAttribute("aria-sort"), "none");
  assert.deepEqual(await selectedNames(r), ["photo.jpg"], "排序不影響選取");
  assert.equal(await cursorName(r), "photo.jpg", "游標跟著原本的項目");
  assert.equal(await focusedPaneIndex(page), 1, "點標題後焦點在清單");

  await header(r, "大小").click();
  await expectNames(r, ["notes.txt", "readme.txt", "photo.jpg", "archive.zip", "setup.exe"]);
  assert.equal(await header(r, "大小").getAttribute("aria-sort"), "ascending");
  await header(r, "類型").click();
  await expectNames(r, ["setup.exe", "photo.jpg", "notes.txt", "readme.txt", "archive.zip"]);
  await header(r, "修改日期").click();
  await expectNames(r, ["notes.txt", "archive.zip", "readme.txt", "photo.jpg", "setup.exe"]);
  await header(r, "名稱").click();
  await expectNames(r, ["archive.zip", "notes.txt", "photo.jpg", "readme.txt", "setup.exe"]);
  await header(r, "名稱").click();
  await expectNames(r, ["setup.exe", "readme.txt", "photo.jpg", "notes.txt", "archive.zip"]);
  assert.match(await header(r, "名稱").textContent(), /▼/);

  // 資料夾一律在前（兩個方向都一樣）
  await header(l, "大小").click();
  await expectNames(l, ["Pictures", "Music", "Downloads", "Documents", "Big", "data.csv", "hello.txt"]);
  await header(l, "大小").click();
  await expectNames(l, ["Big", "Documents", "Downloads", "Music", "Pictures", "hello.txt", "data.csv"]);
  // 換資料夾仍維持排序方式
  await openFolder(page, l, "Documents");
  await expectNames(l, ["Reports", "todo.md", "notes.txt", "report.txt", "budget.xlsx", "letter.docx"]);

  // 各窗格的排序存在工作階段
  await eventually(async () => {
    const saved = await mock(page, () => window.__mock.state.session);
    assert.deepEqual(saved.tabs[0].leftSort, { column: "size", descending: false });
    assert.deepEqual(saved.tabs[0].rightSort, { column: "name", descending: true });
  });
});

appTest(
  "還原工作階段時套用各窗格的排序",
  async (page) => {
    await expectNames(left(page), ["setup.exe", "archive.zip", "photo.jpg", "readme.txt", "notes.txt"]);
    await expectNames(right(page), ["Big", "Documents", "Downloads", "Music", "Pictures", "data.csv", "hello.txt"]);
    assert.equal(await left(page).locator(".list-header button", { hasText: "大小" }).getAttribute("aria-sort"), "descending");
  },
  {
    config: {
      session: {
        tabs: [{ left: `${HOME}\\Downloads`, right: HOME, active: "left", leftSort: { column: "size", descending: true } }],
        selected: 0,
      },
    },
  },
);
