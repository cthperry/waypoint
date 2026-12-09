// 測試共用工具：提供 dist/ 的靜態伺服器、啟動 Chromium、開啟注入假 Tauri 的頁面。
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const root = fileURLToPath(new URL("..", import.meta.url));
const dist = join(root, "dist");
const mockScript = await readFile(join(root, "e2e", "mock-tauri.js"), "utf8");

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png" };

export async function startServer() {
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://localhost");
    let file = normalize(join(dist, decodeURIComponent(url.pathname)));
    if (!file.startsWith(dist) || url.pathname === "/") file = join(dist, "index.html");
    try {
      const body = await readFile(file);
      res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" });
      res.end(body);
    } catch {
      res.writeHead(404);
      res.end();
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { url: `http://127.0.0.1:${server.address().port}/`, close: () => new Promise((r) => server.close(r)) };
}

export async function launch({ scrollbars = false } = {}) {
  // Playwright 不列為相依套件，用環境中已安裝的版本（NODE_PATH 或全域）。
  const { chromium } = require("playwright");
  // 無頭模式預設隱藏捲軸；截圖時打開，比較接近 Windows 上會佔位的捲軸。
  return chromium.launch(scrollbars ? { ignoreDefaultArgs: ["--hide-scrollbars"] } : undefined);
}

/** 開一個新頁面並注入假 Tauri；回傳的頁面已等到兩個窗格都列出內容。 */
export async function openApp(browser, baseUrl, { config = {}, colorScheme = "light", viewport = { width: 1400, height: 820 }, deviceScaleFactor = 1 } = {}) {
  const context = await browser.newContext({ viewport, deviceScaleFactor, colorScheme, locale: "zh-TW" });
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: baseUrl });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => {
    if (m.type() === "error") errors.push(m.text());
  });
  await page.addInitScript(`window.__MOCK_CONFIG__ = ${JSON.stringify(config)};`);
  await page.addInitScript(mockScript);
  await page.goto(baseUrl);
  // 等目前分頁的兩個窗格都列出內容。
  await page.locator('.dual[style*="grid"] .pane').nth(1).locator(".row").first().waitFor();
  return { page, context, errors };
}
