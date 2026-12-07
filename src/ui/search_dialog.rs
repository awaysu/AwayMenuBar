//! 搜尋程式：輸入名稱的一部分，從所有程式（自訂類別＋內建類別）中找出來並啟動，
//! 也可以把找到的程式加入「常用」或某個自訂類別。由「常用」列最後一格開啟。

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
use crate::config::Item;
use crate::dpi::scale;
use crate::icon_cache;
use crate::localization::t;
use crate::shell::*;

const CLASS: &str = "AwayMenuBarSearch";
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;
const ID_ADD: i32 = 3;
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
/// 「加入到」選單的命令：1 = 常用，100 + n = 第 n 個自訂類別
const CMD_FREQUENT: usize = 1;
const CMD_CATEGORY: usize = 100;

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

/// 自訂類別＋內建類別（設定、控制台、附屬應用程式、Office、全部程式）裡的所有程式，去除重複
fn all_programs() -> Vec<Item> {
    let mut items: Vec<Item> = app(|a| {
        a.cfg
            .programs
            .iter()
            .flat_map(|c| c.items.clone())
            .collect()
    });
    collect(builtin::programs(), &mut items);
    let mut seen = HashSet::new();
    items.retain(|i| seen.insert((i.path.to_lowercase(), i.args.clone())));
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

pub unsafe fn open(owner: HWND) {
    let existing = app(|a| a.search);
    if !existing.is_null() {
        SetForegroundWindow(existing);
        return;
    }
    register_class(CLASS, Some(wnd_proc));
    let (dpi, font) = app(|a| (a.dpi, a.fonts.ui));
    let s = |v| scale(v, dpi);
    let (cw, ch, pad) = (s(440), s(460), s(14));
    let title = t("搜尋程式", "Search programs");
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
    let buttons = [
        (ID_ADD, t("加入到… ▾", "Add to… ▾"), pad, s(120), 0),
        (
            ID_OK,
            t("開啟", "Open"),
            cw - pad - bw * 2 - s(8),
            bw,
            BS_DEFPUSHBUTTON as u32,
        ),
        (ID_CANCEL, t("關閉", "Close"), cw - pad - bw, bw, 0),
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

/// 啟動選取的程式，並計入常用統計
unsafe fn launch_selected(hwnd: HWND) {
    let Some(item) = selected(hwnd) else { return };
    let owner = app(|a| {
        a.cfg.record_usage(&item);
        a.hwnd
    });
    DestroyWindow(hwnd);
    launch(owner, &item);
}

/// 「加入到…」：在按鈕下方跳出選單，選「常用」或某個自訂類別（名稱取目前設定裡的）
unsafe fn add_selected(hwnd: HWND) {
    let Some(item) = selected(hwnd) else { return };
    let names: Vec<String> = app(|a| a.cfg.programs.iter().map(|c| c.label()).collect());
    let menu = CreatePopupMenu();
    let label = w(t("常用", "Frequent"));
    AppendMenuW(menu, MF_STRING, CMD_FREQUENT, label.as_ptr());
    if !names.is_empty() {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    }
    for (i, name) in names.iter().enumerate() {
        // 類別名稱裡的 & 要寫成 && 才不會被當成快速鍵
        let text = w(&name.replace('&', "&&"));
        AppendMenuW(menu, MF_STRING, CMD_CATEGORY + i, text.as_ptr());
    }
    let mut rc: RECT = zeroed();
    GetWindowRect(GetDlgItem(hwnd, ID_ADD), &mut rc);
    let flags = TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN;
    let cmd = TrackPopupMenu(menu, flags, rc.left, rc.bottom, 0, hwnd, null()) as usize;
    DestroyMenu(menu);
    let target = match cmd {
        0 => return,
        CMD_FREQUENT => None,
        n => Some(n - CMD_CATEGORY),
    };
    toolbar::add_item_to(hwnd, target, item);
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
                (ID_LIST, NOTIFY_LIST_DBLCLK) | (ID_OK, _) => launch_selected(hwnd),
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
