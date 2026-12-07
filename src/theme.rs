//! 所有 UI 顏色集中在這裡（Light / Dark）。顏色值為 COLORREF（0x00BBGGRR）。

use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

use crate::shell::reg_get_dword;

/// 0xRRGGBB → COLORREF
pub const fn hex(rgb: u32) -> u32 {
    ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF)
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub toolbar_bg: u32,
    pub menu_bg: u32,
    pub dialog_bg: u32,
    /// 輸入框 / TreeView 的底色
    pub field_bg: u32,
    pub text: u32,
    pub text_secondary: u32,
    pub text_disabled: u32,
    pub border: u32,
    pub separator: u32,
    pub hover: u32,
    pub pressed: u32,
    pub selected: u32,
    pub accent: u32,
    pub unlocked_border: u32,
    pub destructive: u32,
}

/// 兩色混合：`t` = 0 回傳 a，255 回傳 b
fn blend(a: u32, b: u32, t: u32) -> u32 {
    let ch = |shift: u32| {
        let (x, y) = ((a >> shift) & 0xFF, (b >> shift) & 0xFF);
        ((x * (255 - t) + y * t) / 255) << shift
    };
    ch(0) | ch(8) | ch(16)
}

/// Windows 系統強調色（COLORREF）；讀不到就回傳 None
fn system_accent() -> Option<u32> {
    // 登錄檔值是 0xAABBGGRR，低 24 位元剛好就是 COLORREF
    reg_get_dword(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\DWM",
        "AccentColor",
    )
    .map(|v| v & 0x00FF_FFFF)
}

fn is_dark_mode() -> bool {
    // 環境變數 AWAYMENUBAR_THEME=dark / light 可強制指定（測試用）；否則跟隨 Windows
    match std::env::var("AWAYMENUBAR_THEME").as_deref() {
        Ok("dark") => return true,
        Ok("light") => return false,
        _ => {}
    }
    reg_get_dword(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        "AppsUseLightTheme",
    ) == Some(0)
}

impl Theme {
    /// 依目前 Windows 設定（AppsUseLightTheme、強調色）建立主題
    pub fn current() -> Theme {
        let dark = is_dark_mode();
        let sys = system_accent();
        if dark {
            // 深色模式下把系統強調色調亮，才能在深色底上看得清楚
            let accent = sys.map_or(hex(0x60CDFF), |c| blend(c, 0xFFFFFF, 115));
            Theme {
                dark,
                toolbar_bg: hex(0x202020),
                menu_bg: hex(0x252525),
                dialog_bg: hex(0x202020),
                field_bg: hex(0x2B2B2B),
                text: hex(0xF5F5F5),
                text_secondary: hex(0xB0B0B0),
                text_disabled: hex(0x707070),
                border: hex(0x454545),
                separator: hex(0x404040),
                hover: hex(0x363636),
                pressed: hex(0x294766),
                selected: hex(0x284D73),
                accent,
                unlocked_border: accent,
                destructive: hex(0xFF6B6B),
            }
        } else {
            let accent = sys.unwrap_or(hex(0x0078D4));
            Theme {
                dark,
                toolbar_bg: hex(0xF3F3F3),
                menu_bg: hex(0xFAFAFA),
                dialog_bg: hex(0xF3F3F3),
                field_bg: hex(0xFFFFFF),
                text: hex(0x202020),
                text_secondary: hex(0x606060),
                text_disabled: hex(0xA0A0A0),
                border: hex(0xD0D0D0),
                separator: hex(0xDADADA),
                hover: hex(0xE5E5E5),
                pressed: hex(0xD6E7F8),
                selected: hex(0xCCE4F7),
                accent,
                unlocked_border: accent,
                destructive: hex(0xD13438),
            }
        }
    }
}
