# AwayMenuBar

Windows 11 的桌面快速啟動列：一條永遠在最上層的小工具列，用 Office 97 Command Bars 的邏輯，
把常用的程式與文件收在幾個下拉選單裡，不必再到開始功能表裡找。

下載：<https://www.awaysu.cc/software/awaymenubar>

## 功能

- **程式**：自己加的程式連結（最多 10 個，直接列在選單最上面）＋內建的 設定、控制台、附屬應用程式、Office、全部程式
- **文件**：自己加的檔案 / 資料夾連結（最多 10 個）＋使用者的文件、檔案總管的常用、下載、圖片、影片
- **常用**：一排 10 格的圖示列，放手動加入的程式；最後一格是「搜尋程式」
- 在內建類別的程式上按右鍵，可加入「常用」或「程式」選單
- 可放在螢幕頂端（標題列高度）或工作列上，解鎖後可左右拖曳、調整寬度
- 淺色 / 深色跟隨 Windows，繁體中文 / English，下拉選單文字大小 0.8x～2.0x
- 不出現在工作列與 Alt+Tab，點擊時不搶走目前程式的鍵盤焦點
- 設定存在 `%APPDATA%\AwayMenuBar\config.json`

## 操作

| 動作 | 結果 |
|---|---|
| 左鍵點「程式」「文件」 | 開啟下拉選單 |
| 右鍵點「程式」「文件」 | 編輯連結 |
| 點「常用」 | 開啟常用圖示列 |
| 點九宮格圖示 | 設定選單（鎖住、連結、語言、位置、關於…） |
| 按住九宮格圖示拖曳 | 左右移動工具列 |

## 建置

需要 Rust（MSVC toolchain）與 Windows 10 / 11。

```
cargo build --release
```

產生 `target\release\AwayMenuBar.exe`（單一執行檔，可直接執行）。

安裝檔用 Inno Setup 6 製作：`powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1`，輸出在 `dist\`。

程式以純 Win32（`windows-sys`）寫成，沒有使用 GUI 框架；選單、工具列都是自繪（GDI / GDI+）。

## 檢查更新

「關於」視窗的「檢查更新」只在按下時連線到 awaysu.cc，送出的只有程式代號、平台與目前版本。

## 作者

© 2026 Chih-Wei Su (Awaysu)
