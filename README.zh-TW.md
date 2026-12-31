# Ferro Commander

[English](README.md) | 繁體中文

以 Rust 撰寫、外觀現代的跨平台雙面板檔案管理員，參考對象是
[Double Commander](https://github.com/doublecmd/doublecmd)。

![兩個面板與側邊的磁碟、伺服器](docs/images/main-zh-TW.png)

## 功能

- **雙面板**：分頁、路徑列、快速篩選、可搜尋的瀏覽紀錄（去過的資料夾與看過的檔案），
  並沿用 Commander 系列的按鍵；按 <kbd>F1</kbd> 可查看全部按鍵。兩個面板也可以同步切換
  資料夾。
- **我的最愛**：本機、伺服器上與壓縮檔裡的資料夾都可以加入，可自訂名稱，順序用拖曳調整；
  雙按分頁就會列出，可快速切換。按路徑開頭的箭頭，也可以前往我的最愛、磁碟與伺服器。
- **背景複製、移動、刪除**：可看進度、可暫停，檔案已存在時會詢問；任意兩處之間
  都可以，包括從一台伺服器到另一台。中斷的複製可以從停下的地方續傳，複製後也可以
  重新讀取驗證。檔案也可以拖到其他程式，或從其他程式拖進來。
- **檔案細節**：一次修改多個項目的權限、時間與屬性，也可包含資料夾裡的所有內容；複製時
  一併保留。可建立符號連結與硬連結。資源回收筒可以瀏覽，並把檔案還原到原本的位置。
  滑鼠停在檔案上，就會提示這個檔案的詳細資訊。
- **抽換式磁碟**：隨身碟、行動硬碟插上就會出現，可在側邊欄掛載、卸載與退出。在 Linux
  上，也可以在這裡解鎖與鎖上加密的磁碟（LUKS）。
- **以外掛連線伺服器**：內附 SFTP、FTP（可用 TLS）、Samba／Windows 共用資料夾
  （SMB 2、3）、WebDAV、NFS（第 3、4 版），以及與 Amazon S3 相容的儲存空間，
  並可透過 rclone 使用 Google 雲端硬碟、OneDrive、Dropbox。除了 Samba 與 NFS，都可以經過
  HTTP 或 SOCKS5 代理伺服器。只有您要求時才會儲存密碼，而且是
  存在系統的密碼管理員。外掛可在設定頁安裝、停用、移除，無法使用的外掛會說明原因。
- **壓縮檔像資料夾一樣開啟**：zip、7z、各種壓縮方式的 tar、RAR，透過 7-Zip 還可以
  開啟 iso、cab、deb 等多種格式。可以直接在壓縮檔裡瀏覽、檢視、搜尋、複製出來，伺服器
  上的或壓縮檔裡的壓縮檔也一樣。可以建立新的壓縮檔，也可設定密碼；zip 可以直接修改
  內容。測試功能會列出損壞的檔案。
- **工具**：依名稱、內容、大小、日期搜尋，可用正規表示式，結果可以像資料夾一樣
  操作；可預覽的批次改名，規則可以儲存；文字（不限長度）、Markdown 文件、圖片（含 SVG）、
  位元組檢視器，也可在另一個面板快速檢視；可尋找與取代的文字編輯器。檢視器與編輯器會為
  程式碼上色。也可以改用其他程式，伺服器上的檔案修改後會詢問是否上傳。可從系統登記的程式中選擇
  開啟檔案的程式，也可設成預設；檢視器支援的檔案，也可以設定雙按時用檢視器開啟。
  在 Windows 上，檔案的右鍵選單可以再開啟檔案總管的選單。檔案名稱可以連同時間與大小
  寫成文字檔清單。
- **比較**：兩個資料夾可以雙向或單向同步，伺服器與壓縮檔也可以；執行前一定先列出預計
  的動作。兩個檔案可以並排比較，文字的差異可以合併。也可以依內容找出重複的檔案。
- **校驗碼**：計算與驗證，格式與 `sha256sum` 系列及 SFV 相同。大檔案可以分割，之後再
  合併回來。
- **檢視方式**：詳細資料、只列名稱的多欄清單、縮圖；每個分頁各自記住。所有子資料夾的
  檔案可以列在同一個清單裡。分頁可以鎖定、命名、拖曳換位置。
- **保持上次的樣子**：下次啟動時，視窗回到原來的位置與大小，分頁也全部還在；伺服器上的
  分頁等您要連線時才連線。每個資料夾會記住您最後選的排序。不需要的話都可以關閉。
- **自訂工具列**：可放指令、資料夾和外部程式，並把選取的檔案交給程式。資料夾與程式可以
  直接拖進來，按鈕也可以拖曳換位置。所有指令的快速鍵都可以更改。
- **外觀**：淺色與深色、任何解析度都清晰，介面有正體中文與英文。檔案可以用內建的簡潔圖示，
  也可以改用 Windows 檔案總管或 Linux 桌面佈景的圖示。字型可以自選；可以放大整個介面，
  也可以只放大檢視器、編輯器與比較頁裡的文字（Ctrl 加滑鼠滾輪）。

![同步資料夾：執行前先列出每個動作](docs/images/sync-zh-TW.png)

| 連線到伺服器 | 搜尋 |
|---|---|
| ![連線視窗](docs/images/connect-zh-TW.png) | ![搜尋頁面](docs/images/search-zh-TW.png) |

## 支援的系統

請到[發佈頁](https://github.com/yhchiu/ferro-commander/releases)下載：

| 系統 | 最舊版本 | 套件 |
|------|----------|------|
| Debian、Ubuntu 及其衍生版，64 位元 | Debian 10 | `ferro-commander_*_amd64.deb` |
| Windows，64 位元 | Windows 7 | `ferro-commander-*-windows-x86_64-setup.exe`，或免安裝的 `.zip` |
| Windows，32 位元 | Windows 7 | `ferro-commander-*-windows-i686-setup.exe`，或免安裝的 `.zip` |

安裝程式可以安裝給所有使用者，沒有系統管理員權限時也能只安裝給自己。安裝新版會取代舊版，
並保留您的設定。安裝程式沒有數位簽章，所以 Windows 會先警告：按「其他資訊」，再按「仍要執行」。
發佈頁的 `SHA256SUMS` 是各檔案的校驗碼。要略過所有詢問，請用 `/S`，搭配 `/AllUsers` 或
`/CurrentUser`，並可在最後加上 `/D=C:\某個資料夾`。

Windows 版可在 Windows Server 2012 上執行。Windows 7 的部分以設定成該版本的 Wine
測試過，也逐一確認了它啟動時用到的系統函式在 Windows 7 都存在，但還沒有人在真正的
Windows 7 上試過。

程式旁邊有名為 `portable.txt` 的檔案時（內容不拘），所有設定都存在同一處的 `settings`
資料夾，適合放在隨身碟上使用；從唯讀的磁碟也能執行。密碼則一律由所用電腦的密碼管理員
保管，不會放進這個資料夾。

畫面以 OpenGL 繪製；沒有 OpenGL 時（許多虛擬機器如此）會自動改用軟體繪製，也可用
`ferrocmd --renderer software` 指定。

在 Linux 上，掛載由 UDisks2 負責，密碼由 GNOME Keyring 等 Secret Service 保管；
沒有它們時，其他功能仍可使用。

RAR 與少見的壓縮格式由 unrar 或 7-Zip 讀取。Windows 套件已附上 7-Zip；在 Linux 上，
缺少程式時會顯示安裝指令。

Google 雲端硬碟、OneDrive、Dropbox 需要 [rclone](https://rclone.org) 1.75.2 或更新的版本，
它不隨附於本程式，在 Windows 上需要 Windows 10 以上。沒有安裝或版本太舊時，程式會說明
如何安裝；多數 Linux 發行版內附的版本都太舊。登入時使用瀏覽器，網頁上顯示的是 rclone
而不是 Ferro Commander，密碼管理員裡只會保存登入狀態。所有 rclone 使用者共用的 Google
用戶端 ID 即將停用，建議[建立自己的用戶端 ID](https://rclone.org/drive/#making-your-own-client-id)
（免費）。

在 Windows 上，OneDrive、Dropbox 等同步程式的資料夾裡，有些檔案只在雲端。本程式會用
小雲朵標示這些檔案，也不會為了縮圖而下載它們。搜尋檔案內容、計算校驗碼、尋找重複檔案，
或依內容同步資料夾之前，會先說明最多會下載多少，並可選擇略過。

程式內部發生錯誤時，會把報告寫到設定資料夾（通常是 `~/.config/ferro-commander` 或
`%APPDATA%\Ferro Commander`）的 `crash.txt`，下次啟動時會告知。報告不含檔案、
資料夾或伺服器的名稱，也不會傳送到任何地方。如果是因為系統沒有可用的記憶體而結束，
下次啟動時也會告知，並說明當時正在做什麼。但如果是系統為此停止了本程式（Linux 可能會
這麼做），就只能告知程式曾被停止。

NFS 伺服器依用戶端告知的使用者編號判斷權限，而且許多伺服器只接受 Linux 保留給 root
的連接埠。一般 Linux 使用者要連線時，伺服器匯出的資料夾需要加上 `insecure` 選項。
目前不支援 Kerberos。

## 建置

安裝 [Rust](https://rustup.rs) 後（會自動選用正確版本）：

```bash
cargo build --workspace
```

```bash
FERRO_PLUGINS=target/debug cargo run -p ferro-commander
```

以下指令把套件放進 `dist`：

```bash
scripts/build-deb.sh
```

```bash
scripts/build-windows.sh x86_64
```

```bash
scripts/build-windows.sh i686
```

第一個在 Debian 10 容器中建置，需要 Docker。後兩個在 Linux 上執行，需要 MinGW-w64、
Wine、curl、7z、zip、unzip 與 `pip install pefile`。

測試方式、程式架構與外掛的寫法請見[英文說明](README.md#checks)。

`ferrocmd --plugins` 會列出所有外掛與無法使用的原因。外掛能做的事與程式本身一樣多，
請只安裝您信任的外掛。

## 授權

Copyright (C) Yu-Hsiung Chiu

Ferro Commander 是自由軟體，您可以依
[GNU 通用公共授權條款第 3 版](LICENSE)散布與修改。本程式不附帶任何擔保。
