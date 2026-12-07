//! 內建類別（不可編輯，內容每次開選單時自動產生）：
//! 程式：控制台、附屬應用程式、Office、全部程式
//! 文件：USER 的文件、下載、圖片、影片

use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::SystemTime;

use windows_sys::core::GUID;
use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Videos,
};

use crate::config::Item;
use crate::localization::{is_english, t};
use crate::shell::{expand_env, known_folder, reg_get_string, search_path};

/// 資料夾類別最多列出幾個最近修改的項目
const MAX_FOLDER_ENTRIES: usize = 25;

/// 選單樹的節點
pub enum Node {
    Item(Item),
    /// (名稱, 圖示來源路徑；None = 資料夾圖示, 內容)
    Sub(String, Option<String>, Vec<Node>),
    Sep,
}

fn item(name: &str, path: String) -> Node {
    Node::Item(Item::new(name, path))
}

/// 指定參數與圖示來源的項目
fn item_with(name: &str, path: String, args: &str, icon: &str) -> Node {
    Node::Item(Item {
        name: name.to_string(),
        path,
        args: args.to_string(),
        icon: expand_env(icon),
    })
}

/// 「設定」App 的圖示來源（ms-settings: 連結本身沒有圖示）
const SETTINGS_ICON: &str = r"%SystemRoot%\ImmersiveControlPanel\SystemSettings.exe";

pub fn programs() -> Vec<Node> {
    let office = office();
    let office_icon = office.iter().find_map(|n| match n {
        Node::Item(it) => Some(it.path.clone()),
        _ => None,
    });
    vec![
        Node::Sub(
            t("設定", "Settings").into(),
            Some(expand_env(SETTINGS_ICON)),
            settings(),
        ),
        Node::Sub(
            t("控制台", "Control Panel").into(),
            search_path("control.exe"),
            control_panel(),
        ),
        Node::Sub(t("附屬應用程式", "Accessories").into(), None, accessories()),
        Node::Sub("Office".into(), office_icon, office),
        Node::Sub(t("全部程式", "All Programs").into(), None, all_programs()),
    ]
}

pub fn documents() -> Vec<Node> {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "USER".into());
    let docs = if is_english() {
        format!("{user}'s Documents")
    } else {
        format!("{user} 的文件")
    };
    vec![
        folder_cat(docs, &FOLDERID_Documents),
        folder_cat(t("下載", "Downloads").into(), &FOLDERID_Downloads),
        folder_cat(t("圖片", "Pictures").into(), &FOLDERID_Pictures),
        folder_cat(t("影片", "Videos").into(), &FOLDERID_Videos),
    ]
}

/// 只列出這台電腦上找得到的執行檔。每項：(中文名, 英文名, 執行檔)
fn found(list: &[(&'static str, &'static str, &str)]) -> Vec<Node> {
    list.iter()
        .filter_map(|(zh, en, exe)| search_path(exe).map(|p| item(t(zh, en), p)))
        .collect()
}

/// 設定類別：常用的系統設定入口
fn settings() -> Vec<Node> {
    let mut v = vec![item_with(
        t("設定", "Settings"),
        "ms-settings:".into(),
        "",
        SETTINGS_ICON,
    )];
    v.extend(found(&[
        ("系統資訊", "System Information", "msinfo32.exe"),
        ("裝置管理員", "Device Manager", "devmgmt.msc"),
    ]));
    if let Some(rundll) = search_path("rundll32.exe") {
        // 系統內容 →「環境變數」對話框
        v.push(item_with(
            t("環境變數", "Environment Variables"),
            rundll,
            "sysdm.cpl,EditEnvironmentVariables",
            r"%SystemRoot%\System32\sysdm.cpl",
        ));
    }
    v.push(item_with(
        t("藍牙與裝置", "Bluetooth & devices"),
        "ms-settings:bluetooth".into(),
        "",
        r"%SystemRoot%\System32\bthprops.cpl,2",
    ));
    v
}

fn control_panel() -> Vec<Node> {
    let mut v = found(&[
        ("程式和功能", "Programs and Features", "appwiz.cpl"),
        ("網路連線", "Network Connections", "ncpa.cpl"),
        ("系統內容", "System Properties", "sysdm.cpl"),
        ("電源選項", "Power Options", "powercfg.cpl"),
        ("音效", "Sound", "mmsys.cpl"),
        ("滑鼠", "Mouse", "main.cpl"),
        ("日期和時間", "Date and Time", "timedate.cpl"),
        ("地區", "Region", "intl.cpl"),
        ("磁碟管理", "Disk Management", "diskmgmt.msc"),
        ("電腦管理", "Computer Management", "compmgmt.msc"),
        ("服務", "Services", "services.msc"),
        ("事件檢視器", "Event Viewer", "eventvwr.msc"),
        ("工作排程器", "Task Scheduler", "taskschd.msc"),
        ("登錄編輯程式", "Registry Editor", "regedit.exe"),
    ]);
    if let Some(cpl) = search_path("firewall.cpl") {
        // firewall.cpl 本身沒有圖示資源，借用防火牆控制台的
        let at = v.len() - 6;
        v.insert(
            at,
            item_with(
                t("Windows 防火牆", "Windows Firewall"),
                cpl,
                "",
                r"%SystemRoot%\System32\FirewallControlPanel.dll,0",
            ),
        );
    }
    v
}

fn accessories() -> Vec<Node> {
    found(&[
        ("記事本", "Notepad", "notepad.exe"),
        ("小畫家", "Paint", "mspaint.exe"),
        ("小算盤", "Calculator", "calc.exe"),
        ("剪取工具", "Snipping Tool", "SnippingTool.exe"),
        ("檔案總管", "File Explorer", "explorer.exe"),
        ("命令提示字元", "Command Prompt", "cmd.exe"),
        ("Windows PowerShell", "Windows PowerShell", "powershell.exe"),
        ("工作管理員", "Task Manager", "taskmgr.exe"),
        ("遠端桌面連線", "Remote Desktop Connection", "mstsc.exe"),
        ("字元對應表", "Character Map", "charmap.exe"),
    ])
}

/// 從 App Paths 登錄檔偵測已安裝的 Office 程式
fn office() -> Vec<Node> {
    [
        ("Word", "WINWORD.EXE"),
        ("Excel", "EXCEL.EXE"),
        ("PowerPoint", "POWERPNT.EXE"),
        ("Outlook", "OUTLOOK.EXE"),
        ("OneNote", "ONENOTE.EXE"),
        ("Access", "MSACCESS.EXE"),
    ]
    .iter()
    .filter_map(|(name, exe)| {
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
        reg_get_string(HKEY_LOCAL_MACHINE, &key, None)
            .map(|p| p.trim_matches('"').to_string())
            .filter(|p| !p.is_empty())
            .map(|p| item(name, p))
    })
    .collect()
}

// ───────────── 全部程式：合併「所有使用者」與「目前使用者」的開始功能表 ─────────────

#[derive(Default)]
struct Folder {
    /// 以小寫名稱排序 → (顯示名稱, 內容)
    subs: BTreeMap<String, (String, Folder)>,
    items: BTreeMap<String, (String, String)>,
}

fn scan(dir: &Path, into: &mut Folder) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if path.is_dir() {
            let entry = into
                .subs
                .entry(name.to_lowercase())
                .or_insert_with(|| (name, Folder::default()));
            scan(&path, &mut entry.1);
        } else {
            let ext = path
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if ext == "lnk" || ext == "url" {
                let stem = path
                    .file_stem()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(name);
                into.items
                    .entry(stem.to_lowercase())
                    .or_insert_with(|| (stem, path.to_string_lossy().into_owned()));
            }
        }
    }
}

fn folder_nodes(f: Folder) -> Vec<Node> {
    let mut out = Vec::new();
    for (_, (name, sub)) in f.subs {
        let children = folder_nodes(sub);
        if !children.is_empty() {
            out.push(Node::Sub(name, None, children));
        }
    }
    out.extend(f.items.into_values().map(|(name, path)| item(&name, path)));
    out
}

fn all_programs() -> Vec<Node> {
    let mut root = Folder::default();
    for dir in [
        r"%ProgramData%\Microsoft\Windows\Start Menu\Programs",
        r"%APPDATA%\Microsoft\Windows\Start Menu\Programs",
    ] {
        scan(Path::new(&expand_env(dir)), &mut root);
    }
    folder_nodes(root)
}

// ───────────── 資料夾類別：「開啟資料夾」＋最近修改的項目 ─────────────

fn folder_cat(name: String, id: &GUID) -> Node {
    match known_folder(id) {
        Some(dir) => folder_node(name, dir),
        None => Node::Sub(name, None, vec![]),
    }
}

/// 把一個資料夾變成子選單（內建的文件類別、以及自訂文件類別裡的資料夾都用這個）
pub fn folder_node(name: String, dir: String) -> Node {
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    let mut entries: Vec<(SystemTime, String, String)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            if md.file_attributes() & HIDDEN_OR_SYSTEM != 0 {
                return None;
            }
            let time = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            Some((
                time,
                e.file_name().to_string_lossy().into_owned(),
                e.path().to_string_lossy().into_owned(),
            ))
        })
        .collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.0)); // 最新的在最上面

    let mut out = vec![item(t("開啟資料夾", "Open folder"), dir.clone())];
    if !entries.is_empty() {
        out.push(Node::Sep);
    }
    out.extend(
        entries
            .into_iter()
            .take(MAX_FOLDER_ENTRIES)
            .map(|(_, name, path)| item(&name, path)),
    );
    Node::Sub(name, Some(dir), out)
}
