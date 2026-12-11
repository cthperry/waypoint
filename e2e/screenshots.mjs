// 產生介面截圖供目視檢查：node e2e/screenshots.mjs [輸出資料夾] [縮放倍率]
// 預設輸出到 e2e/.out/，倍率 1；淺色與深色各一組（主畫面、側邊欄、命令面板、右鍵選單、衝突對話框、批次改名）。
import { mkdir } from "node:fs/promises";
import { startServer, launch, openApp } from "./harness.mjs";

const outDir = process.argv[2] ?? new URL("./.out/", import.meta.url).pathname;
const scale = Number(process.argv[3] ?? 1);
await mkdir(outDir, { recursive: true });
const out = (name) => `${outDir.replace(/\/?$/, "/")}${name}`;

const server = await startServer();
const browser = await launch({ scrollbars: true });
try {
  for (const colorScheme of ["light", "dark"]) {
    const HOME = "C:\\Users\\perry";
    const config = {
      session: {
        tabs: [{ left: HOME, right: `${HOME}\\Downloads`, active: "left" }],
        selected: 0,
        favorites: [
          { name: "Documents", path: `${HOME}\\Documents` },
          { name: "季報", path: `${HOME}\\Documents\\Reports` },
          { name: "相片 2026", path: `${HOME}\\Pictures\\2026` },
          { name: "備份", path: "D:\\Backup" },
        ],
        sidebar: { collapsed: false, width: 200 },
      },
    };
    const { page, context, errors } = await openApp(browser, server.url, { colorScheme, deviceScaleFactor: scale, config });
    const left = page.locator(".pane").nth(0);
    const right = page.locator(".pane").nth(1);

    // 主畫面：左側文件夾選取兩個檔案，右側是下載。
    await left.locator(".row", { hasText: "Documents" }).dblclick();
    await left.locator(".row", { hasText: "letter.docx" }).waitFor();
    await left.locator(".row", { hasText: "letter.docx" }).click();
    await left.locator(".row", { hasText: "report.txt" }).click({ modifiers: ["Shift"] });
    await page.keyboard.press("Control+t");
    await page.keyboard.press("Control+Tab");
    await page.waitForTimeout(150);
    await page.screenshot({ path: out(`main-${colorScheme}.png`) });

    // 側邊欄：滑鼠停在一個我的最愛上（顯示移除按鈕），目前位置標示
    await page.locator(".side-item.favorite", { hasText: "季報" }).hover();
    await page.screenshot({ path: out(`sidebar-${colorScheme}.png`) });
    await page.mouse.move(700, 500);

    // 命令面板：空白查詢與模糊篩選
    await page.keyboard.press("Control+Shift+P");
    await page.locator(".palette").waitFor();
    await page.screenshot({ path: out(`palette-${colorScheme}.png`) });
    await page.keyboard.type("複製");
    await page.locator(".palette-hit").first().waitFor();
    await page.screenshot({ path: out(`palette-filter-${colorScheme}.png`) });
    await page.keyboard.press("Escape");

    // 磁碟選單
    await left.locator(".drive-button").click();
    await page.locator(".drive-menu .drive-item").first().waitFor();
    await page.screenshot({ path: out(`drives-${colorScheme}.png`) });
    await page.keyboard.press("Escape");

    // 右鍵選單
    await left.locator(".row", { hasText: "notes.txt" }).click({ button: "right" });
    await page.locator(".context-menu").waitFor();
    await page.screenshot({ path: out(`menu-${colorScheme}.png`) });
    await page.keyboard.press("Escape");

    // 衝突對話框
    await left.locator(".row", { hasText: "notes.txt" }).click();
    await page.keyboard.press("F5");
    await page.locator('[role="dialog"]').waitFor();
    await page.screenshot({ path: out(`conflict-${colorScheme}.png`) });
    await page.keyboard.press("Escape");

    // 批次改名（有一個問題項目）
    await left.locator(".row", { hasText: "budget.xlsx" }).click();
    await left.locator(".row", { hasText: "todo.md" }).click({ modifiers: ["Shift"] });
    await page.keyboard.press("F2");
    const dialog = page.locator('[role="dialog"]');
    await dialog.waitFor();
    await dialog.locator("label", { hasText: "前綴" }).locator("input").fill("2026-");
    await dialog.locator("label", { hasText: "加流水號" }).locator("input").check();
    await dialog.locator(".preview-row.changed").first().waitFor();
    await page.screenshot({ path: out(`rename-${colorScheme}.png`) });
    await page.keyboard.press("Escape");

    // 十萬個項目
    await right.locator(".crumb", { hasText: "perry" }).click();
    await right.locator(".row", { hasText: "Big" }).dblclick();
    await right.locator(".row", { hasText: "file000001.txt" }).waitFor();
    await page.keyboard.press("End");
    await page.waitForTimeout(100);
    await page.screenshot({ path: out(`big-${colorScheme}.png`) });

    if (errors.length) throw new Error(errors.join("\n"));
    await context.close();
  }
} finally {
  await browser.close();
  await server.close();
}
console.log(`截圖已存到 ${outDir}`);
