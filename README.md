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
- 右鍵選單：開啟、複製路徑、在檔案總管中顯示、計算 SHA-256（背景計算，可取消、可複製結果）等。
- 資料夾比對（Ctrl+Shift+D 或狀態列「比對」）：依名稱配對左右兩側（不分大小寫），標示只在左側、只在右側、相同、不同。
  預設看大小與修改時間（容許 2 秒誤差，相容 FAT）；可勾選「比對內容」用 SHA-256 確認，或「含子資料夾」往下比對並統計各子資料夾。
  比對列可「選取不同與僅單側的項目」（接著按 F5 就複製到另一側）、「只顯示差異」、「結束比對」；任一側換資料夾時比對會結束（同步瀏覽中則自動重新比對）。
- 同步瀏覽（Ctrl+Shift+S，狀態列顯示開關）：在作用中的窗格進入子資料夾、上一層或上一頁時，另一側跟著走到對應的相對路徑；另一側沒有該資料夾時會提示並留在原處。
- 複製後驗證（狀態列勾選）：複製完成後用 SHA-256 比對來源與目的地，不一致會列為失敗。
- 快速預覽（Space）：圖片、文字與程式碼（含行號，自動判斷 UTF-8／UTF-16／Big5，最多讀 256 KB）、PDF、音訊與影片、ZIP 內容清單；資料夾顯示項目數與檔案合計大小，其他類型顯示基本資料。預覽時按 ↑／↓ 切換項目，Space 或 Esc 關閉。
- 預覽窗格（Ctrl+P 或狀態列的「預覽窗格」按鈕）：在右側持續顯示作用中窗格游標所在的項目。
- ZIP 當成資料夾瀏覽：在 `.zip` 上按 Enter 就能進入，路徑寫成 `C:\資料\備份.zip\內層\資料夾`，麵包屑、上一層都照常運作。壓縮檔內為唯讀：F5 會把選取的項目解壓縮到另一側，移動、改名、刪除會被擋下；在壓縮檔內按 Enter 會先解到暫存資料夾再用預設程式開啟。右鍵選單另有「解壓縮到另一側」，把整個壓縮檔解到另一側的同名新資料夾。

## 快捷鍵

| 按鍵 | 動作 |
| --- | --- |
| Enter / 雙擊 | 開啟（ZIP 會進入瀏覽） |
| Space | 快速預覽（再按一次或 Esc 關閉，↑／↓ 切換項目） |
| Ctrl+Space | 選取／取消選取游標所在項目 |
| Ctrl+P | 顯示／隱藏預覽窗格 |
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
| Ctrl+Shift+D | 開始 / 結束資料夾比對 |
| Ctrl+Shift+S | 開關同步瀏覽 |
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

- `crates/core`：核心邏輯（列舉、排序、路徑、工作階段、複製移動、批次改名、資料夾比對、SHA-256），不依賴介面，有完整測試。
- `src-tauri`：Tauri 應用程式與介面呼叫的指令。
- `src`：React 介面。

## 預覽的安全設定

圖片、PDF、影音是由 WebView 透過 Tauri 的 asset 協定直接讀取本機檔案（`src-tauri/tauri.conf.json` 的 `app.security.assetProtocol`）。
因為這是個人用的檔案總管、任何資料夾都可能要預覽，允許範圍設為所有路徑（`**`，含隱藏檔）；
CSP 只對 `img-src`、`media-src`、`frame-src` 開放 `asset:` 與 `http://asset.localhost`，不允許載入外部網站內容。
文字、資料夾統計、ZIP 清單一律由 Rust 在背景執行緒讀取並有大小上限；從 ZIP 解出來預覽的檔案放在系統暫存資料夾的 `perry-file-manager-preview`，每次啟動後第一次使用時清空。

目前限制：只支援 ZIP（不支援 7z、RAR，也不支援加密的 ZIP 項目與 ZIP 內的 ZIP 瀏覽）；Markdown 以純文字顯示；「解壓縮到另一側」尚無進度與取消。
