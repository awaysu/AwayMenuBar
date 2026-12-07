//! 關於視窗。

use std::mem::zeroed;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::renderer::{draw_text, Gfx};
use super::{apply_theme, create_dialog, dialog_msg, register_class};
use crate::app::app;
use crate::config::{Config, Item};
use crate::dpi::scale;
use crate::localization::t;
use crate::shell::*;
use crate::update;

const CLASS: &str = "AwayMenuBarAbout";
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;
const ID_PATH: i32 = 100;
const ID_UPDATE: i32 = 101;
/// 背景執行緒查完更新後送回來（lParam = Box<Result<UpdateInfo, String>>）
const WM_UPDATE_RESULT: u32 = WM_APP + 20;
const COPYRIGHT: &str = "© 2026 Chih-Wei Su (Awaysu)";

thread_local! {
    /// 檢查更新的狀態文字（顯示在按鈕上方）
    static STATUS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn set_status(hwnd: HWND, text: &str) {
    STATUS.with(|s| *s.borrow_mut() = text.to_string());
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 1) };
}
const ES_READONLY: u32 = 0x0800;

pub unsafe fn open(owner: HWND) {
    let existing = app(|a| a.about);
    if !existing.is_null() {
        SetForegroundWindow(existing);
        return;
    }
    register_class(CLASS, Some(wnd_proc));
    let (dpi, font) = app(|a| (a.dpi, a.fonts.ui));
    let s = |v| scale(v, dpi);
    let (cw, ch, pad) = (s(440), s(286), s(20));
    STATUS.with(|s| s.borrow_mut().clear());
    let title = format!("{} AwayMenuBar", t("關於", "About"));
    let hwnd = create_dialog(CLASS, &title, owner, cw, ch, false);
    if hwnd.is_null() {
        return;
    }
    // 設定檔路徑：唯讀輸入框，可以選取與複製
    let path = Config::path().display().to_string();
    let edit_style = WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_READONLY;
    ctl(
        hwnd,
        "EDIT",
        &path,
        edit_style,
        WS_EX_CLIENTEDGE,
        pad,
        s(172),
        cw - pad * 2,
        s(26),
        ID_PATH,
        font,
    );
    ctl(
        hwnd,
        "BUTTON",
        t("檢查更新(&U)", "Check for &updates"),
        WS_TABSTOP,
        0,
        pad,
        ch - s(14) - s(32),
        s(130),
        s(32),
        ID_UPDATE,
        font,
    );
    let ok = ctl(
        hwnd,
        "BUTTON",
        t("確定", "OK"),
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        0,
        cw - pad - s(90),
        ch - s(14) - s(32),
        s(90),
        s(32),
        ID_OK,
        font,
    );
    apply_theme(hwnd);
    app(|a| a.about = hwnd);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(ok);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let (dpi, fonts_ui, fonts_title, theme) = app(|a| (a.dpi, a.fonts.ui, a.fonts.title, a.theme));
    let s = |v| scale(v, dpi);
    let (pad, right) = (s(20), s(420));
    {
        // 48×48 的九宮格圖示
        let g = Gfx::new(hdc);
        g.icon_dots(pad as f32, s(18) as f32, s(48) as f32, theme.accent);
    }
    let line = |y: i32, h: i32| RECT {
        left: pad + s(64),
        top: y,
        right,
        bottom: y + h,
    };
    draw_text(
        hdc,
        fonts_title,
        theme.text,
        &line(s(18), s(28)),
        &w("AwayMenuBar"),
        DT_LEFT,
    );
    let version = format!("{} {}", t("版本", "Version"), env!("CARGO_PKG_VERSION"));
    draw_text(
        hdc,
        fonts_ui,
        theme.text_secondary,
        &line(s(46), s(20)),
        &w(&version),
        DT_LEFT,
    );

    let full = |y: i32| RECT {
        left: pad,
        top: y,
        right,
        bottom: y + s(20),
    };
    let desc = t("Windows 桌面快速啟動列", "Windows Desktop Quick Launcher");
    draw_text(hdc, fonts_ui, theme.text, &full(s(78)), &w(desc), DT_LEFT);
    draw_text(
        hdc,
        fonts_ui,
        theme.text,
        &full(s(100)),
        &w(COPYRIGHT),
        DT_LEFT,
    );
    draw_text(
        hdc,
        fonts_ui,
        theme.accent,
        &full(s(122)),
        &w(update::DOWNLOAD_PAGE),
        DT_LEFT,
    );
    let label = t("設定檔位置：", "Config file:");
    draw_text(
        hdc,
        fonts_ui,
        theme.text_secondary,
        &full(s(148)),
        &w(label),
        DT_LEFT,
    );
    let status = STATUS.with(|s| s.borrow().clone());
    draw_text(
        hdc,
        fonts_ui,
        theme.text_secondary,
        &full(s(208)),
        &w(&status),
        DT_LEFT | DT_END_ELLIPSIS,
    );
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = dialog_msg(hwnd, msg, wp, lp) {
        return r;
    }
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_COMMAND => {
            match (wp & 0xFFFF) as i32 {
                ID_OK | ID_CANCEL => {
                    DestroyWindow(hwnd);
                }
                ID_UPDATE => {
                    // 只在按下時連線；在背景執行緒查，查完用訊息送回來
                    EnableWindow(GetDlgItem(hwnd, ID_UPDATE), 0);
                    set_status(hwnd, t("正在檢查更新…", "Checking for updates…"));
                    let target = hwnd as isize;
                    std::thread::spawn(move || {
                        let result = Box::into_raw(Box::new(update::check()));
                        if PostMessageW(target as HWND, WM_UPDATE_RESULT, 0, result as isize) == 0 {
                            drop(Box::from_raw(result)); // 視窗已經關了
                        }
                    });
                }
                _ => {}
            }
            0
        }
        WM_UPDATE_RESULT => {
            let result = *Box::from_raw(lp as *mut Result<update::UpdateInfo, String>);
            EnableWindow(GetDlgItem(hwnd, ID_UPDATE), 1);
            match result {
                Ok(info) if info.newer => {
                    let found = t("有新版本：", "New version available: ");
                    set_status(hwnd, &format!("{found}{}", info.latest));
                    let ask = t("要開啟下載頁面嗎？", "Open the download page?");
                    let text = format!("{found}{}\n{ask}", info.latest);
                    if msg_box(hwnd, &text, MB_YESNO | MB_ICONINFORMATION) == IDYES {
                        let item = Item::new("", info.page_url);
                        launch(hwnd, &item);
                    }
                }
                Ok(info) => {
                    let text = t("已是最新版本", "You have the latest version");
                    set_status(hwnd, &format!("{text} ({})", info.latest));
                }
                Err(e) => {
                    let text = t("無法檢查更新：", "Could not check for updates: ");
                    set_status(hwnd, &format!("{text}{e}"));
                }
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            app(|a| {
                if a.about == hwnd {
                    a.about = null_mut();
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
