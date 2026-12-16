//! 連結的編輯對話框（強制回應）：數個文字欄位＋確定 / 取消。

use std::cell::RefCell;
use std::mem::zeroed;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{apply_theme, create_dialog, dialog_msg, register_class};
use crate::app::app;
use crate::config::{file_label, Page};
use crate::dpi::scale;
use crate::localization::t;
use crate::shell::*;

const CLASS: &str = "AwayMenuBarItemEditor";
const ID_OK: i32 = 1;
const ID_CANCEL: i32 = 2;
const ID_FIELD0: i32 = 200;
const ID_BROWSE0: i32 = 300;
const EM_SETSEL: u32 = 0x00B1;
/// 欄位數上限（名稱 / 路徑 / 參數）
const MAX_FIELDS: usize = 8;

pub struct Field<'a> {
    /// 可含快速鍵，例如 "名稱(&N)："
    pub label: &'a str,
    pub value: &'a str,
    /// 不得為空白
    pub required: bool,
    /// 右側加上「…」瀏覽按鈕
    pub browse: bool,
}

struct Running {
    required: Vec<bool>,
    /// None = 進行中；Some(None) = 取消；Some(Some(v)) = 確定
    result: Option<Option<Vec<String>>>,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

/// 顯示對話框並等待使用者按下確定或取消。確定時回傳各欄位的內容（已去頭尾空白）。
pub unsafe fn prompt(owner: HWND, title: &str, fields: &[Field]) -> Option<Vec<String>> {
    register_class(CLASS, Some(wnd_proc));
    let (dpi, font) = app(|a| (a.dpi, a.fonts.ui));
    let s = |v| scale(v, dpi);
    let n = fields.len().min(MAX_FIELDS) as i32;
    let (cw, pad, label_w, row) = (s(480), s(14), s(84), s(40));
    let ch = pad + n * row + s(6) + s(32) + pad;
    let dlg = create_dialog(CLASS, title, owner, cw, ch, false);
    if dlg.is_null() {
        return None;
    }

    for (i, f) in fields.iter().take(MAX_FIELDS).enumerate() {
        let y = pad + i as i32 * row;
        let browse_w = if f.browse { s(32) + s(6) } else { 0 };
        ctl(
            dlg,
            "STATIC",
            f.label,
            0,
            0,
            pad,
            y + s(5),
            label_w,
            s(22),
            -1,
            font,
        );
        ctl(
            dlg,
            "EDIT",
            f.value,
            WS_TABSTOP | ES_AUTOHSCROLL as u32,
            WS_EX_CLIENTEDGE,
            pad + label_w,
            y,
            cw - pad * 2 - label_w - browse_w,
            s(28),
            ID_FIELD0 + i as i32,
            font,
        );
        if f.browse {
            ctl(
                dlg,
                "BUTTON",
                "…",
                WS_TABSTOP,
                0,
                cw - pad - s(32),
                y,
                s(32),
                s(28),
                ID_BROWSE0 + i as i32,
                font,
            );
        }
    }
    let by = ch - pad - s(32);
    let ok = t("確定", "OK");
    ctl(
        dlg,
        "BUTTON",
        ok,
        WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        0,
        cw - pad - s(190),
        by,
        s(90),
        s(32),
        ID_OK,
        font,
    );
    ctl(
        dlg,
        "BUTTON",
        t("取消", "Cancel"),
        WS_TABSTOP,
        0,
        cw - pad - s(90),
        by,
        s(90),
        s(32),
        ID_CANCEL,
        font,
    );
    apply_theme(dlg);

    let required = fields.iter().take(MAX_FIELDS).map(|f| f.required).collect();
    RUNNING.with(|r| {
        *r.borrow_mut() = Some(Running {
            required,
            result: None,
        })
    });
    EnableWindow(owner, 0);
    ShowWindow(dlg, SW_SHOW);
    let first = GetDlgItem(dlg, ID_FIELD0);
    SetFocus(first);
    SendMessageW(first, EM_SETSEL, 0, -1);

    let mut msg: MSG = zeroed();
    while RUNNING.with(|r| r.borrow().as_ref().is_some_and(|r| r.result.is_none())) {
        let got = GetMessageW(&mut msg, null_mut(), 0, 0);
        if got <= 0 {
            if got == 0 {
                PostQuitMessage(msg.wParam as i32); // 把 WM_QUIT 還給外層訊息迴圈
            }
            break;
        }
        // IsDialogMessage：Tab 切換欄位、Enter = 確定、Esc = 取消、Alt+快速鍵
        if IsDialogMessageW(dlg, &msg) == 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    EnableWindow(owner, 1);
    DestroyWindow(dlg);
    SetForegroundWindow(owner);
    RUNNING
        .with(|r| r.borrow_mut().take())
        .and_then(|r| r.result)
        .flatten()
}

unsafe fn field_text(dlg: HWND, i: usize) -> Option<String> {
    let edit = GetDlgItem(dlg, ID_FIELD0 + i as i32);
    if edit.is_null() {
        return None;
    }
    let mut buf = [0u16; 2048];
    GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
    Some(from_w(&buf).trim().to_string())
}

unsafe fn on_ok(dlg: HWND) {
    let values: Vec<String> = (0..MAX_FIELDS).map_while(|i| field_text(dlg, i)).collect();
    let required = RUNNING.with(|r| {
        r.borrow()
            .as_ref()
            .map(|r| r.required.clone())
            .unwrap_or_default()
    });
    // 必填欄位空白：留在對話框，把焦點放到那一欄
    if let Some(bad) = values
        .iter()
        .zip(&required)
        .position(|(v, req)| *req && v.is_empty())
    {
        SetFocus(GetDlgItem(dlg, ID_FIELD0 + bad as i32));
        return;
    }
    finish(Some(values));
}

fn finish(result: Option<Vec<String>>) {
    RUNNING.with(|r| {
        if let Some(running) = r.borrow_mut().as_mut() {
            running.result = Some(result);
        }
    });
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = dialog_msg(hwnd, msg, wp, lp) {
        return r;
    }
    match msg {
        WM_COMMAND => {
            match (wp & 0xFFFF) as i32 {
                ID_OK => on_ok(hwnd),
                ID_CANCEL => finish(None),
                id if id >= ID_BROWSE0 => {
                    let field = ID_FIELD0 + (id - ID_BROWSE0);
                    let picked = match app(|a| a.editor_page) {
                        Page::Favorites | Page::Programs => pick_program(hwnd),
                        // 文件連結：原本是資料夾就選資料夾，否則選檔案
                        Page::Documents => {
                            let current = field_text(hwnd, (field - ID_FIELD0) as usize)
                                .unwrap_or_default();
                            if std::path::Path::new(&expand_env(&current)).is_dir() {
                                pick_folder(hwnd, t("選擇資料夾", "Choose a folder"))
                            } else {
                                pick_document(hwnd)
                            }
                        }
                    };
                    if let Some(path) = picked {
                        SetWindowTextW(GetDlgItem(hwnd, field), w(&path).as_ptr());
                        // 文件連結：選完之後，名稱直接改成檔案 / 資料夾的名稱
                        if app(|a| a.editor_page) == Page::Documents {
                            let name = w(&file_label(&path));
                            SetWindowTextW(GetDlgItem(hwnd, ID_FIELD0), name.as_ptr());
                        }
                    }
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            finish(None);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
