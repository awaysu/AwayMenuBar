//! AwayMenuBar — 永遠置頂、貼在標題列高度的快速啟動列。
//! 操作邏輯像 Office 97 Command Bars，外觀是 Windows 11 Fluent Design。
#![windows_subsystem = "windows"]
#![allow(clippy::missing_safety_doc)]

mod app;
mod autostart;
mod builtin_categories;
mod config;
mod dpi;
mod icon_cache;
mod localization;
mod most_used;
mod shell;
mod theme;
mod ui;
mod update;

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_TREEVIEW_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use app::app;
use localization::{set_english, t};
use shell::{msg_box, w};

fn main() {
    unsafe {
        // 只允許一個執行個體
        CreateMutexW(null(), 0, w("Local\\AwayMenuBar.SingleInstance").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as _);
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TREEVIEW_CLASSES,
        };
        InitCommonControlsEx(&icc);
        ui::renderer::startup();
        shell::allow_dark_mode();
        set_english(app(|a| a.cfg.lang == "en"));

        if ui::toolbar::create().is_null() {
            msg_box(
                null_mut(),
                t("無法建立視窗。", "Could not create the window."),
                MB_ICONERROR,
            );
            return;
        }

        // 事件驅動的訊息迴圈：沒有訊息時執行緒完全休眠
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            // 對話框的鍵盤導覽（Tab / Enter / Esc）
            let dialogs = app(|a| [a.editor, a.about, a.search]);
            if dialogs
                .iter()
                .any(|&d| !d.is_null() && IsDialogMessageW(d, &msg) != 0)
            {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
