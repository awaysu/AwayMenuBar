//! 選單的資料模型，以及三個選單（程式 / 文件 / 設定）的內容。
//! 繪製與互動在 popup_menu.rs，三個選單共用同一套。

use std::rc::Rc;

use crate::app::app;
use crate::autostart;
use crate::builtin_categories::{self as builtin, Node};
use crate::config::{Item, Kind, BAR_HEIGHTS, FREQUENT_SLOTS, MENU_SCALES};
use crate::localization::t;
use crate::shell::{expand_env, quick_access, search_path, QUICK_ACCESS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    ToggleLock,
    EditPrograms,
    EditDocuments,
    About,
    ToggleAutostart,
    Exit,
    /// true = English
    Language(bool),
    MenuScale(i32),
    BarHeight(i32),
    /// 位置：true = 工作列，false = 標題列
    Dock(bool),
    /// 開啟「搜尋程式」視窗
    Search,
}

pub enum MenuItemKind {
    /// 啟動程式 / 開啟文件
    Launch(Item),
    Command(Command),
    Submenu(Rc<Vec<MenuItem>>),
    /// 把程式加入「常用」(None) 或第 n 個程式自訂類別
    AddTo(Option<usize>, Item),
    /// 把程式從第 from 個程式自訂類別移到第 to 個
    MoveTo { from: usize, to: usize, item: Item },
    /// 從「常用」移除
    RemoveFrequent(Item),
    Separator,
    /// 灰色不可點（例如「（空白）」）
    Disabled,
}

#[derive(Clone)]
pub enum MenuIcon {
    None,
    /// Windows Shell 提供的檔案 / 資料夾圖示
    Shell(String),
    /// Segoe Fluent Icons 字元
    Glyph(&'static str),
    /// 同上，但用警示紅色（結束程式）
    DestructiveGlyph(&'static str),
    /// 勾選欄：true 時畫勾
    Check(bool),
}

/// 項目的滑鼠右鍵選單
#[derive(Clone, Copy, PartialEq)]
pub enum Context {
    None,
    /// 內建程式類別裡的項目：可加入常用 / 自訂類別
    Add,
    /// 第 n 個程式自訂類別裡的項目：可加入常用 / 移到其他自訂類別
    Custom(usize),
    /// 常用列上的項目：可移除
    Frequent,
}

pub struct MenuItem {
    pub text: String,
    pub icon: MenuIcon,
    pub kind: MenuItemKind,
    pub context: Context,
}

impl MenuItem {
    fn command(text: &str, icon: MenuIcon, cmd: Command) -> MenuItem {
        MenuItem {
            text: text.to_string(),
            icon,
            kind: MenuItemKind::Command(cmd),
            context: Context::None,
        }
    }

    fn submenu(text: &str, icon: MenuIcon, items: Vec<MenuItem>) -> MenuItem {
        MenuItem {
            text: text.to_string(),
            icon,
            kind: MenuItemKind::Submenu(Rc::new(items)),
            context: Context::None,
        }
    }

    fn separator() -> MenuItem {
        MenuItem {
            text: String::new(),
            icon: MenuIcon::None,
            kind: MenuItemKind::Separator,
            context: Context::None,
        }
    }

    /// 可以被選取 / 點擊
    pub fn enabled(&self) -> bool {
        !matches!(self.kind, MenuItemKind::Separator | MenuItemKind::Disabled)
    }
}

// Segoe Fluent Icons
const GLYPH_LOCK: &str = "\u{E72E}";
const GLYPH_UNLOCK: &str = "\u{E785}";
const GLYPH_APPS: &str = "\u{E71D}";
const GLYPH_DOCUMENT: &str = "\u{E8A5}";
const GLYPH_SETTINGS: &str = "\u{E713}";
const GLYPH_INFO: &str = "\u{E946}";
const GLYPH_EXIT: &str = "\u{E7E8}";
const GLYPH_GLOBE: &str = "\u{E774}";
const GLYPH_FONT_SIZE: &str = "\u{E8E9}";
const GLYPH_HEIGHT: &str = "\u{E740}";
const GLYPH_STAR: &str = "\u{E734}";
const GLYPH_SEARCH: &str = "\u{E721}";
const GLYPH_POSITION: &str = "\u{E7C4}";
const GLYPH_REMOVE: &str = "\u{E74D}";

fn disabled(text: &str) -> MenuItem {
    MenuItem {
        text: text.to_string(),
        icon: MenuIcon::None,
        kind: MenuItemKind::Disabled,
        context: Context::None,
    }
}

fn launch_item(it: Item, context: Context) -> MenuItem {
    MenuItem {
        text: it.name.clone(),
        icon: MenuIcon::Shell(expand_env(it.icon_source())),
        kind: MenuItemKind::Launch(it),
        context,
    }
}

/// `context`：這棵樹裡的程式項目按右鍵時出現的選單
fn from_nodes(nodes: Vec<Node>, context: Context) -> Vec<MenuItem> {
    if nodes.is_empty() {
        return vec![disabled(t("（空白）", "(empty)"))];
    }
    nodes
        .into_iter()
        .map(|node| match node {
            Node::Sep => MenuItem::separator(),
            Node::Item(it) => launch_item(it, context),
            Node::Sub(name, icon, children) => {
                // 沒指定圖示來源的分類：用一般資料夾的圖示
                let icon = icon.unwrap_or_else(|| expand_env("%SystemRoot%"));
                MenuItem::submenu(&name, MenuIcon::Shell(icon), from_nodes(children, context))
            }
        })
        .collect()
}

/// 程式 / 文件選單：自訂類別、分隔線、內建類別
pub fn category_menu(kind: Kind) -> Vec<MenuItem> {
    let cats = app(|a| a.cfg.cats(kind).clone());
    let mut menu = Vec::new();
    for (i, c) in cats.into_iter().enumerate() {
        if kind == Kind::Documents && !c.folder.is_empty() {
            // 文件類別 = 一個資料夾：列出「開啟資料夾」＋最近修改的檔案
            let node = builtin::folder_node(c.label(), expand_env(&c.folder));
            menu.extend(from_nodes(vec![node], Context::None));
            continue;
        }
        // 程式自訂類別的項目可用右鍵加入常用 / 移到其他自訂類別
        let context = match kind {
            Kind::Programs => Context::Custom(i),
            Kind::Documents => Context::None,
        };
        let node = Node::Sub(
            c.label(),
            None,
            c.items.into_iter().map(Node::Item).collect(),
        );
        menu.extend(from_nodes(vec![node], context));
    }
    if !menu.is_empty() {
        menu.push(MenuItem::separator());
    }
    menu.extend(match kind {
        // 內建程式類別（設定～全部程式）的項目可用右鍵加入常用 / 自訂類別
        Kind::Programs => from_nodes(builtin::programs(), Context::Add),
        Kind::Documents => {
            let mut docs = builtin::documents();
            // 「USER 的文件」下面：檔案總管的「常用」（釘選的資料夾＋最近使用的檔案）
            let explorer = search_path("explorer.exe");
            let mut nodes = Vec::new();
            if let Some(exe) = &explorer {
                let mut open = Item::new(t("開啟常用", "Open Home"), exe.clone());
                open.args = QUICK_ACCESS.to_string();
                nodes.push(Node::Item(open));
                nodes.push(Node::Sep);
            }
            let items = quick_access(30);
            nodes.extend(
                items
                    .into_iter()
                    .map(|(name, path)| Node::Item(Item::new(&name, path))),
            );
            docs.insert(1, Node::Sub(t("常用", "Frequent").into(), explorer, nodes));
            from_nodes(docs, Context::None)
        }
    });
    menu
}

/// 「常用」列：固定 `FREQUENT_SLOTS` 格，不足的補上不能點的空格
pub fn frequent_menu() -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = app(|a| a.cfg.frequent())
        .into_iter()
        .map(|it| launch_item(it, Context::Frequent))
        .collect();
    while items.len() < FREQUENT_SLOTS - 1 {
        items.push(disabled(""));
    }
    // 最後一格固定是「搜尋程式」，不能移除
    items.push(MenuItem::command(
        t("搜尋程式…", "Search programs…"),
        MenuIcon::Glyph(GLYPH_SEARCH),
        Command::Search,
    ));
    items
}

/// 程式項目的右鍵選單
pub fn context_menu(item: &Item, context: Context) -> Vec<MenuItem> {
    let entry = |text: &str, icon: MenuIcon, kind: MenuItemKind| MenuItem {
        text: text.to_string(),
        icon,
        kind,
        context: Context::None,
    };
    if context == Context::Frequent {
        return vec![entry(
            t("從常用移除", "Remove from Frequent"),
            MenuIcon::Glyph(GLYPH_REMOVE),
            MenuItemKind::RemoveFrequent(item.clone()),
        )];
    }
    let source = match context {
        Context::Custom(ci) => Some(ci),
        _ => None,
    };
    let mut menu = vec![
        entry(
            t("加入常用", "Add to Frequent"),
            MenuIcon::Glyph(GLYPH_STAR),
            MenuItemKind::AddTo(None, item.clone()),
        ),
        MenuItem::separator(),
        disabled(if source.is_some() {
            t("移動到自訂類別：", "Move to category:")
        } else {
            t("加入自訂類別：", "Add to category:")
        }),
    ];
    let folder = expand_env("%SystemRoot%");
    let names: Vec<String> = app(|a| a.cfg.programs.iter().map(|c| c.label()).collect());
    let mut any = false;
    for (i, name) in names.iter().enumerate() {
        let kind = match source {
            Some(from) if from == i => continue, // 自己所在的類別
            Some(from) => MenuItemKind::MoveTo {
                from,
                to: i,
                item: item.clone(),
            },
            None => MenuItemKind::AddTo(Some(i), item.clone()),
        };
        menu.push(entry(name, MenuIcon::Shell(folder.clone()), kind));
        any = true;
    }
    if !any {
        menu.push(disabled(if source.is_some() {
            t("（沒有其他自訂類別）", "(no other categories)")
        } else {
            t("（沒有自訂類別）", "(no custom categories)")
        }));
    }
    menu
}

pub fn settings_menu() -> Vec<MenuItem> {
    let (locked, english, pct, height, on_taskbar) = app(|a| {
        (
            a.cfg.locked,
            a.cfg.lang == "en",
            a.cfg.menu_scale,
            a.cfg.bar_height,
            a.cfg.on_taskbar(),
        )
    });
    let positions = vec![
        MenuItem::command(
            t("標題列", "Title bar"),
            MenuIcon::Check(!on_taskbar),
            Command::Dock(false),
        ),
        MenuItem::command(
            t("工作列", "Taskbar"),
            MenuIcon::Check(on_taskbar),
            Command::Dock(true),
        ),
    ];

    let languages = vec![
        MenuItem::command(
            "繁體中文",
            MenuIcon::Check(!english),
            Command::Language(false),
        ),
        MenuItem::command("English", MenuIcon::Check(english), Command::Language(true)),
    ];
    let scales = MENU_SCALES
        .iter()
        .map(|&s| {
            let label = format!("{}.{}x", s / 100, s % 100 / 10);
            MenuItem::command(&label, MenuIcon::Check(s == pct), Command::MenuScale(s))
        })
        .collect();
    let heights = BAR_HEIGHTS
        .iter()
        .map(|&h| {
            let label = if h == 0 {
                t("自動", "Auto").to_string()
            } else {
                format!("{h} px")
            };
            MenuItem::command(&label, MenuIcon::Check(h == height), Command::BarHeight(h))
        })
        .collect();
    let preferences = vec![
        MenuItem::submenu(
            t("語言", "Language"),
            MenuIcon::Glyph(GLYPH_GLOBE),
            languages,
        ),
        MenuItem::submenu(
            t("位置", "Position"),
            MenuIcon::Glyph(GLYPH_POSITION),
            positions,
        ),
        MenuItem::submenu(
            t("下拉選單文字大小", "Menu text size"),
            MenuIcon::Glyph(GLYPH_FONT_SIZE),
            scales,
        ),
        MenuItem::submenu(
            t("工具列高度", "Bar height"),
            MenuIcon::Glyph(GLYPH_HEIGHT),
            heights,
        ),
        MenuItem::separator(),
        MenuItem::command(
            t("開機自動啟動", "Start with Windows"),
            MenuIcon::Check(autostart::enabled()),
            Command::ToggleAutostart,
        ),
    ];

    let lock = if locked {
        MenuItem::command(
            t("取消鎖住", "Unlock"),
            MenuIcon::Glyph(GLYPH_UNLOCK),
            Command::ToggleLock,
        )
    } else {
        MenuItem::command(
            t("鎖住", "Lock"),
            MenuIcon::Glyph(GLYPH_LOCK),
            Command::ToggleLock,
        )
    };
    vec![
        lock,
        MenuItem::separator(),
        MenuItem::command(
            t("程式類別…", "Program categories…"),
            MenuIcon::Glyph(GLYPH_APPS),
            Command::EditPrograms,
        ),
        MenuItem::command(
            t("文件類別…", "Document categories…"),
            MenuIcon::Glyph(GLYPH_DOCUMENT),
            Command::EditDocuments,
        ),
        MenuItem::separator(),
        MenuItem::submenu(
            t("設定", "Settings"),
            MenuIcon::Glyph(GLYPH_SETTINGS),
            preferences,
        ),
        MenuItem::command(
            t("關於與版本…", "About…"),
            MenuIcon::Glyph(GLYPH_INFO),
            Command::About,
        ),
        MenuItem::separator(),
        MenuItem::command(
            t("結束 AwayMenuBar", "Exit AwayMenuBar"),
            MenuIcon::DestructiveGlyph(GLYPH_EXIT),
            Command::Exit,
        ),
    ]
}
