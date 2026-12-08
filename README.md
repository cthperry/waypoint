# Waypoint

Windows 檔案總管替代工具，以 WinUI 3（Windows App SDK）與 .NET 10 開發。

## 目前進度：MVP 第三階段

- 檔案作業：F5 複製、F6 移動到另一側窗格；作業依序排隊，狀態列顯示進度；同名時可選保留兩者、覆蓋或略過
- 批次改名（F2）：尋找取代（可用規則運算式）、前後綴、流水號、大小寫，套用前即時預覽並檢查重複與非法字元；Ctrl+Z 或狀態列按鈕可復原
- Delete 刪除到資源回收筒
- 右鍵選單：開啟、複製／移動到另一側、批次改名、刪除、複製路徑、在檔案總管中顯示

### 先前階段

- 多分頁：Ctrl+T 開新分頁（沿用目前兩側路徑）、Ctrl+W 關閉，重開程式會還原上次的分頁
- 雙窗格：左右並排，作用中的窗格以強調色框線標示，在清單按 Tab 切換到另一側
- 每個窗格可上一頁、下一頁、上一層（Alt+←、Alt+→、Alt+↑），Ctrl+R 重新整理
- 路徑列可直接輸入路徑，支援環境變數（例如 `%USERPROFILE%\Downloads`）
- 即時篩選目前資料夾，支援萬用字元 `*`、`?`
- 資料夾在前、檔名自然排序（file2 排在 file10 前面）
- 背景讀取資料夾，慢速磁碟不會卡住畫面
- 按 Enter 或連按兩下開啟資料夾或檔案，Backspace 回上一層

## 專案結構

| 路徑 | 內容 |
| --- | --- |
| `src/Waypoint.Core` | 與介面無關的核心邏輯：資料夾列舉、排序、篩選、瀏覽紀錄 |
| `src/Waypoint.App` | WinUI 3 桌面程式 |
| `tests/Waypoint.Core.Tests` | 核心邏輯的 xUnit 測試 |

## 在 Windows 上建置

需要 Windows 10 1809 以上與 .NET 10 SDK。

```powershell
dotnet test tests/Waypoint.Core.Tests
dotnet build src/Waypoint.App -c Release -r win-x64 -p:Platform=x64
```

執行檔在 `src/Waypoint.App/bin/x64/Release/net10.0-windows10.0.19041.0/win-x64/Waypoint.exe`。

每次推送後 GitHub Actions 也會自動編譯，可在該次執行的 Artifacts 下載 `Waypoint-win-x64` 直接試用。
