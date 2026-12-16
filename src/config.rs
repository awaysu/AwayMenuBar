//! 設定檔：%APPDATA%\AwayMenuBar\config.json
//! 只存使用者自己加的連結與「常用」；內建類別（控制台、下載…）由 builtin_categories.rs
//! 自動產生，不可編輯。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 程式 / 文件選單最上面，使用者自己加的連結最多幾個
pub const MAX_LINKS: usize = 10;
/// 設定檔格式版本
const VERSION: u32 = 6;
/// 「我的最愛」列顯示幾格（最後一格固定是「搜尋程式」）
pub const FREQUENT_SLOTS: usize = 10;
/// 「我的最愛」最多幾個程式
pub const MAX_FAVORITES: usize = FREQUENT_SLOTS - 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Programs,
    Documents,
}

/// 「我的最愛與連結」設定視窗的頁面（也是三份可編輯清單）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Favorites,
    Programs,
    Documents,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Favorites, Page::Programs, Page::Documents];

    /// 這份清單最多幾項
    pub fn max(self) -> usize {
        match self {
            Page::Favorites => MAX_FAVORITES,
            Page::Programs | Page::Documents => MAX_LINKS,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Item {
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
    /// 圖示來源（留空 = 用 path 本身的圖示）。內建項目用它指定 .cpl 或其他程式的圖示。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
}

impl Item {
    pub fn new(name: &str, path: String) -> Item {
        Item {
            name: name.to_string(),
            path,
            ..Default::default()
        }
    }

    /// 選單上要顯示哪個檔案的圖示
    pub fn icon_source(&self) -> &str {
        if self.icon.is_empty() {
            &self.path
        } else {
            &self.icon
        }
    }

    pub fn same_target(&self, other: &Item) -> bool {
        self.path.eq_ignore_ascii_case(&other.path) && self.args == other.args
    }
}

/// 第 4 版以前的「自訂類別」：只在讀舊設定檔時用，轉成連結後就不再寫回
#[derive(Deserialize, Clone, Debug, Default)]
pub struct LegacyCategory {
    pub name: String,
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default)]
    pub folder: String,
}

/// 舊版預設自訂類別的名稱（沒被使用者改過名）
const LEGACY_DEFAULT_NAMES: [&str; 10] = [
    "自訂一", "自訂二", "自訂三", "自訂四", "自訂五", "Custom 1", "Custom 2", "Custom 3",
    "Custom 4", "Custom 5",
];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    #[serde(default)]
    pub version: u32,
    /// 鎖住時不能移動、不能調整寬度
    #[serde(default = "yes")]
    pub locked: bool,
    /// 視窗左上角（實體像素）；None 表示使用預設位置。只有 x 有作用，y 由 `dock` 決定。
    #[serde(default)]
    pub pos: Option<(i32, i32)>,
    /// 工具列放在哪裡："title"（螢幕頂端的標題列高度）或 "taskbar"（工作列上）
    #[serde(default = "default_dock")]
    pub dock: String,
    /// 寬度（實體像素）；None 表示使用預設寬度
    #[serde(default)]
    pub width: Option<i32>,
    /// 介面語言："zh"（繁體中文）或 "en"
    #[serde(default = "default_lang")]
    pub lang: String,
    /// 下拉選單文字大小（百分比，100 = 與工具列文字相同）
    #[serde(default = "default_menu_scale")]
    pub menu_scale: i32,
    /// 工具列高度（96 DPI 下的像素）；0 = 自動（標準標題列高度）
    #[serde(default)]
    pub bar_height: i32,
    /// 程式選單最上面的連結（最多 `MAX_LINKS` 個）
    #[serde(default)]
    pub program_links: Vec<Item>,
    /// 文件選單最上面的連結：檔案或資料夾（最多 `MAX_LINKS` 個）
    #[serde(default)]
    pub document_links: Vec<Item>,
    /// 「我的最愛」列的程式（依顯示順序）
    #[serde(default)]
    pub pinned: Vec<Item>,
    /// 舊版的自訂類別，讀進來後轉成連結
    #[serde(default, skip_serializing)]
    programs: Vec<LegacyCategory>,
    #[serde(default, skip_serializing)]
    documents: Vec<LegacyCategory>,
}

/// 可選的下拉選單文字大小
pub const MENU_SCALES: [i32; 7] = [80, 100, 120, 140, 160, 180, 200];
/// 可選的工具列高度（0 = 自動）
pub const BAR_HEIGHTS: [i32; 7] = [0, 24, 28, 32, 36, 40, 48];

fn yes() -> bool {
    true
}

fn default_lang() -> String {
    "zh".into()
}

fn default_dock() -> String {
    "title".into()
}

fn default_menu_scale() -> i32 {
    140
}

impl Config {
    pub fn path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("AwayMenuBar").join("config.json")
    }

    pub fn load() -> Config {
        let mut cfg = match std::fs::read_to_string(Self::path()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
                // 設定檔壞掉：留一份備份再用預設值，避免直接蓋掉使用者資料
                let _ = std::fs::copy(Self::path(), Self::path().with_extension("json.bad"));
                Self::default_config()
            }),
            Err(_) => Self::default_config(),
        };
        if cfg.version < VERSION {
            if (1..5).contains(&cfg.version) {
                // 第 5 版改了自訂類別的格式：先留一份舊設定檔
                let _ = std::fs::copy(Self::path(), Self::path().with_extension("v4.json"));
            }
            cfg.migrate();
            cfg.save();
        }
        cfg
    }

    /// 0.1 版把內建類別也存在設定檔裡；現在它們改為自動產生，從設定檔移除。
    /// 版面也改了（240px、按鈕順序不同），所以位置與寬度回到預設。
    fn migrate(&mut self) {
        if self.version < 2 {
            let user_docs = format!("{} 的文件", std::env::var("USERNAME").unwrap_or_default());
            self.programs
                .retain(|c| c.name != "附屬應用程式" && c.name != "Office");
            self.documents.retain(|c| {
                let old_builtin =
                    [user_docs.as_str(), "下載", "圖片", "影片"].contains(&c.name.as_str());
                // 只移除沒被動過的（裡面只有當初自動放的「開啟資料夾」）
                !(old_builtin && c.items.iter().all(|i| i.name == "開啟資料夾"))
            });
        }
        // 第 3 版：預設自訂類別從 5 個改成 3 個（只移除還是空的自訂四、自訂五）；
        // 工具列多了「常用」按鈕、變寬了，位置與寬度回到預設。
        for cats in [&mut self.programs, &mut self.documents] {
            cats.retain(|c| !(c.items.is_empty() && (c.name == "自訂四" || c.name == "自訂五")));
        }
        if self.version < 3 {
            self.pos = None;
            self.width = None;
        }
        // 第 4 版：文件類別改成「一個類別對應一個資料夾」
        for c in &mut self.documents {
            if c.folder.is_empty() {
                if let Some(i) = c
                    .items
                    .iter()
                    .position(|i| std::path::Path::new(&i.path).is_dir())
                {
                    c.folder = c.items[i].path.clone();
                    c.items.clear();
                }
            }
        }
        // 第 5 版：自訂類別改成直接放在選單上的連結（各最多 MAX_LINKS 個）
        if self.version < 5 {
            let mut links = Vec::new();
            for c in std::mem::take(&mut self.programs) {
                links.extend(c.items);
            }
            push_links(&mut self.program_links, links);

            let mut links = Vec::new();
            for c in std::mem::take(&mut self.documents) {
                if !c.folder.is_empty() {
                    // 預設名稱（自訂一…）沒有意義，改用資料夾本身的名稱
                    let name = if LEGACY_DEFAULT_NAMES.contains(&c.name.as_str()) {
                        file_label(&c.folder)
                    } else {
                        c.name.clone()
                    };
                    links.push(Item::new(&name, c.folder.clone()));
                }
                links.extend(c.items);
            }
            push_links(&mut self.document_links, links);
        }
        // 第 6 版：「我的最愛」還是空的（剛安裝、或從舊版升級）就先放 Windows 開始功能表的
        // 「最常使用」，之後完全由使用者管理
        if self.version < 6 && self.pinned.is_empty() {
            self.pinned = crate::most_used::most_used(MAX_FAVORITES);
        }
        self.version = VERSION;
    }

    pub fn on_taskbar(&self) -> bool {
        self.dock == "taskbar"
    }

    /// 「我的最愛」列的內容（不含最後一格的「搜尋程式」）
    pub fn frequent(&self) -> Vec<Item> {
        self.pinned.iter().take(MAX_FAVORITES).cloned().collect()
    }

    /// 在我的最愛列上拖曳換位置後：`order` 是目前的順序
    pub fn reorder_frequent(&mut self, order: Vec<Item>) {
        self.pinned = order;
        self.save();
    }

    pub fn remove_frequent(&mut self, item: &Item) {
        self.pinned.retain(|i| !i.same_target(item));
        self.save();
    }

    /// 加入某一份清單。已經有同一個目標就不重複加；滿了回傳 false。
    pub fn add_to(&mut self, page: Page, item: Item) -> bool {
        let list = self.list_mut(page);
        if list.iter().any(|i| i.same_target(&item)) {
            return true;
        }
        if list.len() >= page.max() {
            return false;
        }
        list.push(item);
        self.save();
        true
    }

    pub fn list(&self, page: Page) -> &Vec<Item> {
        match page {
            Page::Favorites => &self.pinned,
            Page::Programs => &self.program_links,
            Page::Documents => &self.document_links,
        }
    }

    pub fn list_mut(&mut self, page: Page) -> &mut Vec<Item> {
        match page {
            Page::Favorites => &mut self.pinned,
            Page::Programs => &mut self.program_links,
            Page::Documents => &mut self.document_links,
        }
    }

    pub fn remove_link(&mut self, kind: Kind, item: &Item) {
        let links = self.links_mut(kind);
        if let Some(pos) = links.iter().position(|i| i.same_target(item)) {
            links.remove(pos);
            self.save();
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }

    pub fn links(&self, kind: Kind) -> &Vec<Item> {
        match kind {
            Kind::Programs => &self.program_links,
            Kind::Documents => &self.document_links,
        }
    }

    pub fn links_mut(&mut self, kind: Kind) -> &mut Vec<Item> {
        match kind {
            Kind::Programs => &mut self.program_links,
            Kind::Documents => &mut self.document_links,
        }
    }

    fn default_config() -> Config {
        Config {
            version: 0, // 讓 load() 走一次 migrate + save
            locked: true,
            pos: None,
            dock: default_dock(),
            width: None,
            lang: default_lang(),
            menu_scale: default_menu_scale(),
            bar_height: 0,
            program_links: Vec::new(),
            document_links: Vec::new(),
            pinned: Vec::new(),
            programs: Vec::new(),
            documents: Vec::new(),
        }
    }
}

/// 把 `new` 依序加到 `links`（去除重複），最多 `MAX_LINKS` 個
fn push_links(links: &mut Vec<Item>, new: Vec<Item>) {
    for it in new {
        if links.len() >= MAX_LINKS {
            break;
        }
        if !links.iter().any(|i| i.same_target(&it)) {
            links.push(it);
        }
    }
}

/// 路徑最後一段的名稱（資料夾名稱或含副檔名的檔名）
pub fn file_label(path: &str) -> String {
    let trimmed = path.trim_end_matches(['\\', '/']);
    std::path::Path::new(trimmed)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}
