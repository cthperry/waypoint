# Perry檔案總管

個人用的 Windows 檔案總管替代工具：雙窗格、多分頁、鍵盤優先、批次改名。
以 [Tauri 2](https://tauri.app/) 開發：Rust 核心負責所有檔案操作，介面用 React + TypeScript。

## 目前功能

- 多分頁，每個分頁左右兩個窗格；關閉程式後下次開啟會還原分頁與路徑。
- 路徑列可點麵包屑，或按 Ctrl+L 直接輸入（支援 `%USERPROFILE%`、`~`、網路路徑）。
- 即時篩選（Ctrl+F），支援 `*`、`?` 萬用字元；直接打字可跳到相符的項目。
- 大型資料夾用虛擬清單顯示，捲動不卡。
- 複製（F5）、移動（F6）到另一側：同名時可選保留兩者、覆蓋或略過。覆蓋會先完整複製再替換，失敗不會遺失舊檔。
- 批次改名（F2）：尋找取代、規則運算式、前後綴、流水號、大小寫，即時預覽並檢查問題；Ctrl+Z 復原。
- 刪除（Delete）一律進資源回收筒。
- 右鍵選單：開啟、複製路徑、在檔案總管中顯示等。

## 快捷鍵

| 按鍵 | 動作 |
| --- | --- |
| Enter / 雙擊 | 開啟 |
| Backspace、Alt+↑ | 上一層 |
| Alt+← / Alt+→ | 上一頁 / 下一頁 |
| Tab | 切換左右窗格 |
| F5 / F6 | 複製 / 移動到另一側 |
| F2 | 批次改名 |
| Delete | 刪除到資源回收筒 |
| Ctrl+Z | 復原改名 |
| Ctrl+A | 全選 |
| Ctrl+R | 重新整理 |
| Ctrl+L / Ctrl+F | 輸入路徑 / 篩選 |
| Ctrl+Shift+C | 複製路徑 |
| Ctrl+T / Ctrl+W / Ctrl+Tab | 新分頁 / 關閉分頁 / 切換分頁 |

## 開發

需要 Rust（stable）與 Node.js 22。

```
npm install
npm run tauri dev      # 開發模式
npm test               # 介面工具函式測試
npm run test:e2e       # 介面端對端測試（Chromium + 假的 Tauri 與檔案系統，需要已安裝 Playwright）
npm run screenshots    # 產生淺色／深色介面截圖到 e2e/.out/
cargo test -p perry-core   # 核心測試
npx tauri build        # 產生 target/release/perry-file-manager.exe 與安裝檔
```

GitHub Actions 會在 Windows 上跑測試並產生免安裝版與安裝檔（Actions 頁面的 Artifacts）。

## 結構

- `crates/core`：核心邏輯（列舉、排序、路徑、工作階段、複製移動、批次改名），不依賴介面，有完整測試。
- `src-tauri`：Tauri 應用程式與介面呼叫的指令。
- `src`：React 介面。
