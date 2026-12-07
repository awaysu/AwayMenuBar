//! 設定檔：%APPDATA%\AwayMenuBar\config.json
//! 只存「自訂類別」；內建類別（控制台、下載…）由 builtin.rs 自動產生，不可編輯。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// 每一種（程式 / 文件）最多的自訂類別數
pub const MAX_CATEGORIES: usize = 10;
/// 每個類別最多的項目數
pub const MAX_ITEMS: usize = 500;
/// 設定檔格式版本
const VERSION: u32 = 4;
/// 「常用」列顯示幾個程式
pub const FREQUENT_SLOTS: usize = 10;
/// 使用次數最多記錄幾個程式
const MAX_USAGE: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Programs,
    Documents,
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

/// 預設自訂類別的名稱（中文, 英文）
const DEFAULT_NAMES: [(&str, &str); 5] = [
    ("自訂一", "Custom 1"),
    ("自訂二", "Custom 2"),
    ("自訂三", "Custom 3"),
    ("自訂四", "Custom 4"),
    ("自訂五", "Custom 5"),
];

impl Category {
    /// 顯示用的名稱：還是預設名稱（沒被使用者改過）的類別跟著介面語言顯示，
    /// 使用者自己取的名稱照原樣。
    pub fn label(&self) -> String {
        DEFAULT_NAMES
            .iter()
            .find(|(zh, en)| self.name == *zh || self.name == *en)
            .map_or_else(
                || self.name.clone(),
                |(zh, en)| crate::localization::t(zh, en).to_string(),
            )
    }
}

/// 某個程式被啟動的次數（用來排出「常用」）
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Usage {
    #[serde(flatten)]
    pub item: Item,
    pub count: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Category {
    pub name: String,
    /// 程式類別的內容
    #[serde(default)]
    pub items: Vec<Item>,
    /// 文件類別：這個類別對應的資料夾（選單會列出資料夾內容）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
}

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
    #[serde(default)]
    pub programs: Vec<Category>,
    #[serde(default)]
    pub documents: Vec<Category>,
    /// 從程式選單 / 常用列啟動程式的次數
    #[serde(default)]
    pub usage: Vec<Usage>,
    /// 使用者用右鍵手動加入「常用」的程式（排在最前面）
    #[serde(default)]
    pub pinned: Vec<Item>,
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

fn custom_cats() -> Vec<Category> {
    ["自訂一", "自訂二", "自訂三"]
        .into_iter()
        .map(|n| Category {
            name: n.to_string(),
            ..Default::default()
        })
        .collect()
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
        self.version = VERSION;
    }

    pub fn on_taskbar(&self) -> bool {
        self.dock == "taskbar"
    }

    /// 記一次啟動
    pub fn record_usage(&mut self, item: &Item) {
        let list = &mut self.usage;
        match list.iter_mut().find(|u| u.item.same_target(item)) {
            Some(u) => {
                u.count += 1;
                u.item = item.clone(); // 名稱或圖示可能更新了
            }
            None => list.push(Usage {
                item: item.clone(),
                count: 1,
            }),
        }
        // 次數多的排前面（次數相同時維持原本的先後）；超過上限就丟掉最少用的
        list.sort_by_key(|u| std::cmp::Reverse(u.count));
        list.truncate(MAX_USAGE);
        self.save();
    }

    /// 「常用」列的內容：手動加入的在前，其餘用最常啟動的補滿，共 `FREQUENT_SLOTS` 個
    pub fn frequent(&self) -> Vec<Item> {
        let mut out: Vec<Item> = self.pinned.clone();
        for u in &self.usage {
            if !out.iter().any(|i| i.same_target(&u.item)) {
                out.push(u.item.clone());
            }
        }
        out.truncate(FREQUENT_SLOTS - 1); // 最後一格固定是「搜尋程式」
        out
    }

    /// 手動加入「常用」；滿了就擠掉最早加入的
    pub fn add_frequent(&mut self, item: Item) {
        self.pinned.retain(|i| !i.same_target(&item));
        self.pinned.push(item);
        if self.pinned.len() > FREQUENT_SLOTS - 1 {
            self.pinned.remove(0);
        }
        self.save();
    }

    /// 在常用列上拖曳換位置後：`order` 是常用列目前的順序，前 `keep` 個變成手動加入
    /// （固定在這些位置），其後的仍依使用次數補上。
    pub fn reorder_frequent(&mut self, order: Vec<Item>, keep: usize) {
        let keep = keep.max(self.pinned.len()).min(order.len());
        self.pinned = order.into_iter().take(keep).collect();
        self.save();
    }

    /// 從「常用」移除（手動加入的與使用次數紀錄都清掉）
    pub fn remove_frequent(&mut self, item: &Item) {
        self.pinned.retain(|i| !i.same_target(item));
        self.usage.retain(|u| !u.item.same_target(item));
        self.save();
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

    pub fn cats(&self, kind: Kind) -> &Vec<Category> {
        match kind {
            Kind::Programs => &self.programs,
            Kind::Documents => &self.documents,
        }
    }

    pub fn cats_mut(&mut self, kind: Kind) -> &mut Vec<Category> {
        match kind {
            Kind::Programs => &mut self.programs,
            Kind::Documents => &mut self.documents,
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
            programs: custom_cats(),
            documents: custom_cats(),
            usage: Vec::new(),
            pinned: Vec::new(),
        }
    }
}
