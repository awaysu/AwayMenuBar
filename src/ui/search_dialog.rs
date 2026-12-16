//! 搜尋程式：輸入名稱的一部分，從所有程式（程式連結＋內建類別＋Windows 最常使用）中
//! 找出來並啟動，也可以把找到的程式加入「我的最愛」或「程式」選單。由我的最愛列最後一格開啟。
//! 另有「挑選」模式（新增到我的最愛 / 程式連結）：選一個程式加入，或「瀏覽…」找執行檔。

use std::cell::Cell;

use std::cell::RefCell;
use std::collections::HashSet;
use std::mem::zeroed;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::renderer::{draw_text, fill_rect};
use super::{apply_theme, create_dialog, dialog_msg, register_class, toolbar};
use crate::app::app;
use crate::builtin_categories::{self as builtin, Node};
use crate::config::{Item, Page};
use crate::dpi::scale;
use crate::icon_cache;
use crate::localization::t;
use crate::shell::*;

const CLASS: &str = "AwayMenuBarSearch";
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;
const ID_ADD: i32 = 3;
/// 挑選模式：瀏覽程式位置
const ID_BROWSE: i32 = 4;
const ID_QUERY: i32 = 100;
const ID_LIST: i32 = 101;
const MAX_RESULTS: usize = 300;
/// 清單每列的高度（96 DPI）
const ROW_H: i32 = 26;

const LIST_ADDSTRING: u32 = 0x0180;
const LIST_SETCURSEL: u32 = 0x0186;
const LIST_GETCURSEL: u32 = 0x0188;
const LIST_RESETCONTENT: u32 = 0x0184;
/// LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT | WS_VSCROLL
const LIST_STYLE: u32 = 0x0001 | 0x0010 | 0x0040 | 0x0100 | 0x0020_0000;
const NOTIFY_EDIT_CHANGE: u32 = 0x0300;
const NOTIFY_LIST_DBLCLK: u32 = 2;
const STATE_SELECTED: u32 = 0x0001;
/// 「加入到」選單的命令
const CMD_FREQUENT: usize = 1;
const CMD_PROGRAMS: usize = 2;

#[repr(C)]
struct MeasureItem {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    width: u32,
    height: u32,
    data: usize,
}

#[repr(C)]
struct DrawItem {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    action: u32,
    state: u32,
    hwnd: HWND,
    hdc: HDC,
    rc: RECT,
    data: usize,
}

thread_local! {
    /// None = 搜尋並啟動；Some(page) = 挑選程式加入那一份清單
    static MODE: Cell<Option<Page>> = const { Cell::new(None) };
    /// 所有可搜尋的程式（開啟視窗時收集一次）
    static ALL: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) };
    /// 目前清單上顯示的結果，順序與 ListBox 相同
    static SHOWN: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) };
}

fn collect(nodes: Vec<Node>, out: &mut Vec<Item>) {
    for node in nodes {
        match node {
            Node::Item(it) => out.push(it),
            Node::Sub(_, _, children) => collect(children, out),
            Node::Sep => {}
        }
    }
}

/// 程式連結＋內建類別（設定、控制台、附屬應用程式、Office、全部程式）＋Windows 最常使用
/// 裡的所有程式，去除重複
fn all_programs() -> Vec<Item> {
    let mut items: Vec<Item> = app(|a| a.cfg.program_links.clone());
    collect(builtin::programs(), &mut items);
    items.extend(crate::most_used::most_used(50));
    let mut seen = HashSet::new();
    items.retain(|i| seen.insert((i.path.to_lowercase(), i.args.clone())));
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

/// 搜尋程式並啟動
pub unsafe fn open(owner: HWND) {
    show(owner, None);
}

/// 挑選一個程式加入「我的最愛」或程式連結
pub unsafe fn pick(owner: HWND, page: Page) {
    show(owner, Some(page));
}

unsafe fn show(owner: HWND, mode: Option<Page>) {
    let existing = app(|a| a.search);
    if !existing.is_null() {
        if MODE.with(|m| m.get()) == mode {
            SetForegroundWindow(existing);
            return;
        }
        DestroyWindow(existing);
    }
    MODE.with(|m| m.set(mode));
    register_class(CLASS, Some(wnd_proc));
    let (dpi, font) = app(|a| (a.dpi, a.fonts.ui));
    let s = |v| scale(v, dpi);
    let (cw, ch, pad) = (s(440), s(460), s(14));
    let title = match mode {
        None => t("搜尋程式", "Search programs"),
        Some(Page::Favorites) => t("新增到我的最愛", "Add to Favorites"),
        Some(_) => t("新增程式連結", "Add program link"),
    };
    let hwnd = create_dialog(CLASS, title, owner, cw, ch, false);
    if hwnd.is_null() {
        return;
    }
    ALL.with(|a| *a.borrow_mut() = all_programs());
    let width = cw - pad * 2;
    let edit_style = WS_TABSTOP | ES_AUTOHSCROLL as u32;
    let edit = ctl(
        hwnd,
        "EDIT",
        "",
        edit_style,
        WS_EX_CLIENTEDGE,
        pad,
        pad,
        width,
        s(28),
        ID_QUERY,
        font,
    );
    let list_h = ch - pad * 4 - s(28) - s(32);
    let list_y = pad * 2 + s(28);
    ctl(
        hwnd,
        "LISTBOX",
        "",
        WS_TABSTOP | LIST_STYLE,
        WS_EX_CLIENTEDGE,
        pad,
        list_y,
        width,
        list_h,
        ID_LIST,
        font,
    );
    let (bw, bh, by) = (s(90), s(32), ch - pad - s(32));
    let picking = mode.is_some();
    let buttons = [
        if picking {
            (ID_BROWSE, t("瀏覽…", "Browse…"), pad, s(120), 0)
        } else {
            (ID_ADD, t("加入到… ▾", "Add to… ▾"), pad, s(120), 0)
        },
        (
            ID_OK,
            if picking {
                t("加入", "Add")
            } else {
                t("開啟", "Open")
            },
            cw - pad - bw * 2 - s(8),
            bw,
            BS_DEFPUSHBUTTON as u32,
        ),
        (
            ID_CANCEL,
            if picking {
                t("取消", "Cancel")
            } else {
                t("關閉", "Close")
            },
            cw - pad - bw,
            bw,
            0,
        ),
    ];
    for (id, text, x, w, style) in buttons {
        ctl(
            hwnd,
            "BUTTON",
            text,
            WS_TABSTOP | style,
            0,
            x,
            by,
            w,
            bh,
            id,
            font,
        );
    }
    apply_theme(hwnd);
    app(|a| a.search = hwnd);
    refresh(hwnd);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(edit);
}

/// 依輸入框的文字重新篩選清單（不分大小寫，名稱包含即可）
unsafe fn refresh(hwnd: HWND) {
    let mut buf = [0u16; 128];
    GetWindowTextW(
        GetDlgItem(hwnd, ID_QUERY),
        buf.as_mut_ptr(),
        buf.len() as i32,
    );
    let query = from_w(&buf).trim().to_lowercase();
    let shown: Vec<Item> = ALL.with(|a| {
        a.borrow()
            .iter()
            .filter(|i| query.is_empty() || i.name.to_lowercase().contains(&query))
            .take(MAX_RESULTS)
            .cloned()
            .collect()
    });
    let list = GetDlgItem(hwnd, ID_LIST);
    SendMessageW(list, WM_SETREDRAW, 0, 0);
    SendMessageW(list, LIST_RESETCONTENT, 0, 0);
    for item in &shown {
        SendMessageW(list, LIST_ADDSTRING, 0, w(&item.name).as_ptr() as isize);
    }
    SHOWN.with(|s| *s.borrow_mut() = shown);
    SendMessageW(list, LIST_SETCURSEL, 0, 0); // 預設選第一筆，直接按 Enter 就能開啟
    SendMessageW(list, WM_SETREDRAW, 1, 0);
    InvalidateRect(list, null(), 1);
}

/// 清單上選取的程式
unsafe fn selected(hwnd: HWND) -> Option<Item> {
    let index = SendMessageW(GetDlgItem(hwnd, ID_LIST), LIST_GETCURSEL, 0, 0);
    SHOWN.with(|s| s.borrow().get(usize::try_from(index).ok()?).cloned())
}

/// 啟動選取的程式
unsafe fn launch_selected(hwnd: HWND) {
    let Some(item) = selected(hwnd) else { return };
    let owner = app(|a| a.hwnd);
    DestroyWindow(hwnd);
    launch(owner, &item);
}

/// 「加入到…」：在按鈕下方跳出選單，選「我的最愛」或「程式」選單
unsafe fn add_selected(hwnd: HWND) {
    let Some(item) = selected(hwnd) else { return };
    let menu = CreatePopupMenu();
    let frequent = w(t("我的最愛", "Favorites"));
    let programs = w(t("程式選單", "Programs menu"));
    AppendMenuW(menu, MF_STRING, CMD_FREQUENT, frequent.as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_PROGRAMS, programs.as_ptr());
    let mut rc: RECT = zeroed();
    GetWindowRect(GetDlgItem(hwnd, ID_ADD), &mut rc);
    let flags = TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN;
    let cmd = TrackPopupMenu(menu, flags, rc.left, rc.bottom, 0, hwnd, null()) as usize;
    DestroyMenu(menu);
    match cmd {
        CMD_FREQUENT => {
            toolbar::add_to(hwnd, Page::Favorites, item);
        }
        CMD_PROGRAMS => {
            toolbar::add_to(hwnd, Page::Programs, item);
        }
        _ => {}
    }
}

/// 挑選模式：把選取的程式（或瀏覽找到的執行檔）加入目標清單，成功就關閉視窗
unsafe fn pick_selected(hwnd: HWND, page: Page, browse: bool) {
    let item = if browse {
        let Some(path) = pick_program(hwnd) else { return };
        let p = std::path::Path::new(&path);
        let name = p
            .file_stem()
            .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        Item::new(&name, path)
    } else {
        let Some(item) = selected(hwnd) else { return };
        item
    };
    if toolbar::add_to(hwnd, page, item) {
        DestroyWindow(hwnd);
    }
}

/// 畫清單的一列：圖示＋名稱
unsafe fn draw_item(di: &DrawItem) {
    let Some(item) = SHOWN.with(|s| s.borrow().get(di.item_id as usize).cloned()) else {
        return;
    };
    let (dpi, font, theme) = app(|a| (a.dpi, a.fonts.ui, a.theme));
    let s = |v| scale(v, dpi);
    let bg = if di.state & STATE_SELECTED != 0 {
        theme.selected
    } else {
        theme.field_bg
    };
    fill_rect(di.hdc, &di.rc, bg);
    let size = s(16);
    let icon = icon_cache::get(&expand_env(item.icon_source()), false);
    if !icon.is_null() {
        let y = di.rc.top + (di.rc.bottom - di.rc.top - size) / 2;
        let x = di.rc.left + s(6);
        DrawIconEx(di.hdc, x, y, icon, size, size, 0, null_mut(), DI_NORMAL);
    }
    let text_rc = RECT {
        left: di.rc.left + s(6) + size + s(8),
        right: di.rc.right - s(4),
        ..di.rc
    };
    let flags = DT_LEFT | DT_END_ELLIPSIS;
    draw_text(di.hdc, font, theme.text, &text_rc, &w(&item.name), flags);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = dialog_msg(hwnd, msg, wp, lp) {
        return r;
    }
    match msg {
        WM_MEASUREITEM => {
            let mi = &mut *(lp as *mut MeasureItem);
            mi.height = scale(ROW_H, app(|a| a.dpi)) as u32;
            1
        }
        WM_DRAWITEM => {
            draw_item(&*(lp as *const DrawItem));
            1
        }
        WM_COMMAND => {
            let (id, code) = ((wp & 0xFFFF) as i32, ((wp >> 16) & 0xFFFF) as u32);
            match (id, code) {
                (ID_QUERY, NOTIFY_EDIT_CHANGE) => refresh(hwnd),
                (ID_LIST, NOTIFY_LIST_DBLCLK) | (ID_OK, _) => match MODE.with(|m| m.get()) {
                    Some(page) => pick_selected(hwnd, page, false),
                    None => launch_selected(hwnd),
                },
                (ID_BROWSE, _) => {
                    if let Some(page) = MODE.with(|m| m.get()) {
                        pick_selected(hwnd, page, true);
                    }
                }
                (ID_ADD, _) => add_selected(hwnd),
                (ID_CANCEL, _) => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            ALL.with(|a| a.borrow_mut().clear());
            SHOWN.with(|s| s.borrow_mut().clear());
            app(|a| {
                if a.search == hwnd {
                    a.search = null_mut();
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
