//! 全域狀態（單一 UI 執行緒）。

use std::cell::RefCell;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{CreateFontW, DeleteObject, HFONT};

use crate::config::{Config, Page};
use crate::dpi::{scale, scale_pct};
use crate::localization::is_english;
use crate::shell::w;
use crate::theme::Theme;
use crate::ui::toolbar::ToolbarState;

/// 工具列文字大小（96 DPI 下的像素）= 系統標題列文字 9pt
pub const UI_TEXT_PX: i32 = 12;

/// 依目前 DPI / 語言 / 選單倍率建立的字型；改變時整組重建
pub struct Fonts {
    /// 工具列與對話框文字
    pub ui: HFONT,
    /// 下拉選單文字
    pub menu: HFONT,
    /// 下拉選單的圖示字型（Segoe Fluent Icons，與選單文字同高）
    pub menu_glyph: HFONT,
    /// 關於視窗的程式名稱（較大、SemiBold）
    pub title: HFONT,
}

pub struct App {
    pub cfg: Config,
    /// 工具列視窗
    pub hwnd: HWND,
    pub dpi: i32,
    pub fonts: Fonts,
    pub theme: Theme,
    pub toolbar: ToolbarState,
    pub editor: HWND,
    /// 設定視窗目前顯示的頁面
    pub editor_page: Page,
    pub about: HWND,
    /// 搜尋程式視窗
    pub search: HWND,
}

thread_local! {
    static APP: RefCell<App> = RefCell::new(App {
        cfg: Config::load(),
        hwnd: null_mut(),
        dpi: 96,
        fonts: Fonts { ui: null_mut(), menu: null_mut(), menu_glyph: null_mut(), title: null_mut() },
        theme: Theme::current(),
        toolbar: ToolbarState::default(),
        editor: null_mut(),
        editor_page: Page::Favorites,
        about: null_mut(),
        search: null_mut(),
    });
}

/// 短暫借用全域狀態。
/// 注意：closure 內不可呼叫會重入視窗程序的 API（SendMessage、建立/銷毀視窗、對話框…）。
pub fn app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(&mut a.borrow_mut()))
}

/// 重新讀取 Windows 的淺色/深色設定與強調色
pub fn refresh_theme() {
    let theme = Theme::current();
    app(|a| a.theme = theme);
}

/// DPI、語言或選單倍率改變後重建字型
pub unsafe fn rebuild_fonts(dpi: i32) {
    // 英文用 Segoe UI Variable；中文用微軟正黑體 UI（它的英數字形與 Segoe UI 一致）
    let face = w(if is_english() {
        "Segoe UI Variable Text"
    } else {
        "Microsoft JhengHei UI"
    });
    let glyph_face = w("Segoe Fluent Icons");
    let menu_px = app(|a| scale_pct(UI_TEXT_PX, a.cfg.menu_scale, dpi));
    let mk = |px: i32, weight: i32, face: &[u16]| {
        // DEFAULT_CHARSET = 1、CLEARTYPE_QUALITY = 5
        CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr())
    };
    let fonts = Fonts {
        ui: mk(scale(UI_TEXT_PX, dpi), 400, &face),
        menu: mk(menu_px, 400, &face),
        menu_glyph: mk(menu_px, 400, &glyph_face),
        title: mk(scale(20, dpi), 600, &face),
    };
    let old = app(|a| {
        a.dpi = dpi;
        std::mem::replace(&mut a.fonts, fonts)
    });
    for f in [old.ui, old.menu, old.menu_glyph, old.title] {
        if !f.is_null() {
            DeleteObject(f);
        }
    }
    crate::ui::toolbar::measure_labels();
}
