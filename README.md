# Waypoint

Windows 檔案總管替代工具，以 WinUI 3（Windows App SDK）與 .NET 10 開發。

## 目前進度：MVP 第一階段

- 單窗格瀏覽：上一頁、下一頁、上一層（Alt+←、Alt+→、Alt+↑），F5 重新整理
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
