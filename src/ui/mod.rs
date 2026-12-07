//! UI：工具列、自繪選單、對話框。
//! 這個檔案放三個對話框共用的部分：建立視窗、Light / Dark 主題。

pub mod about_dialog;
pub mod category_editor;
pub mod item_editor;
pub mod menu_model;
pub mod popup_menu;
pub mod renderer;
pub mod search_dialog;
pub mod toolbar;

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::zeroed;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::app::{app, refresh_theme};
use crate::shell::*;

const TVM_SETBKCOLOR: u32 = 0x111D;
const TVM_SETTEXTCOLOR: u32 = 0x111E;

thread_local! {
    /// WM_CTLCOLOR* 要回傳的筆刷必須一直存在，所以依顏色快取（只會有少數幾種）
    static BRUSHES: RefCell<HashMap<u32, HBRUSH>> = RefCell::new(HashMap::new());
}

fn brush(color: u32) -> HBRUSH {
    BRUSHES.with(|b| {
        *b.borrow_mut()
            .entry(color)
            .or_insert_with(|| unsafe { CreateSolidBrush(color) })
    })
}

pub unsafe fn register_class(name: &str, proc: WNDPROC) {
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = proc;
    wc.hInstance = hinstance();
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    let class = w(name);
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc); // 重複註冊會失敗，無妨
}

/// 建立一個工作區大小為 cw×ch（實際像素）的對話框視窗，尚未顯示。
/// 置中於 `owner`（若它是一般視窗）或主螢幕。
pub unsafe fn create_dialog(
    class: &str,
    title: &str,
    owner: HWND,
    cw: i32,
    ch: i32,
    resizable: bool,
) -> HWND {
    let dpi = app(|a| a.dpi);
    let mut style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    if resizable {
        style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
    }
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: ch,
    };
    AdjustWindowRectExForDpi(&mut rc, style, 0, WS_EX_DLGMODALFRAME, dpi as u32);
    let (ww, wh) = (rc.right - rc.left, rc.bottom - rc.top);

    let mut area = RECT {
        left: 0,
        top: 0,
        right: GetSystemMetrics(SM_CXSCREEN),
        bottom: GetSystemMetrics(SM_CYSCREEN),
    };
    let owner_is_dialog =
        !owner.is_null() && GetWindowLongW(owner, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION;
    if owner_is_dialog {
        GetWindowRect(owner, &mut area);
    }
    let x = area.left + (area.right - area.left - ww) / 2;
    let y = (area.top + (area.bottom - area.top - wh) / 2).max(0);
    CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        w(class).as_ptr(),
        w(title).as_ptr(),
        style,
        x,
        y,
        ww,
        wh,
        owner,
        null_mut(),
        hinstance(),
        null(),
    )
}

unsafe extern "system" fn theme_child(child: HWND, dark: LPARAM) -> BOOL {
    let dark = dark != 0;
    let mut name = [0u16; 32];
    GetClassNameW(child, name.as_mut_ptr(), name.len() as i32);
    let class = from_w(&name).to_lowercase();
    let theme = app(|a| a.theme);
    match class.as_str() {
        "button" => set_window_theme(
            child,
            if dark {
                "DarkMode_Explorer"
            } else {
                "Explorer"
            },
        ),
        "edit" => set_window_theme(child, if dark { "DarkMode_CFD" } else { "Explorer" }),
        "systreeview32" => {
            set_window_theme(
                child,
                if dark {
                    "DarkMode_Explorer"
                } else {
                    "Explorer"
                },
            );
            SendMessageW(child, TVM_SETBKCOLOR, 0, theme.field_bg as isize);
            SendMessageW(child, TVM_SETTEXTCOLOR, 0, theme.text as isize);
        }
        _ => {}
    }
    1
}

/// 讓對話框（標題列與所有子控制項）跟隨目前的 Light / Dark 主題
pub unsafe fn apply_theme(hwnd: HWND) {
    let dark = app(|a| a.theme.dark);
    dwm_set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    EnumChildWindows(hwnd, Some(theme_child), dark as isize);
    RedrawWindow(
        hwnd,
        null(),
        null_mut(),
        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME,
    );
}

/// 對話框共用的訊息處理（背景色、控制項配色、系統主題變更）。
/// 回傳 Some 表示已處理。
pub unsafe fn dialog_msg(hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
    let theme = app(|a| a.theme);
    match msg {
        WM_ERASEBKGND => {
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            FillRect(wp as HDC, &rc, brush(theme.dialog_bg));
            Some(1)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = wp as HDC;
            SetTextColor(hdc, theme.text);
            SetBkColor(hdc, theme.dialog_bg);
            Some(brush(theme.dialog_bg) as LRESULT)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if theme.dark => {
            let hdc = wp as HDC;
            SetTextColor(hdc, theme.text);
            SetBkColor(hdc, theme.field_bg);
            Some(brush(theme.field_bg) as LRESULT)
        }
        WM_SETTINGCHANGE => {
            refresh_theme();
            apply_theme(hwnd);
            Some(0)
        }
        _ => None,
    }
}
