//! Shell 圖示快取：同一個檔案（或同一種副檔名）只向 Shell 要一次圖示。
//! 圖示在第一次被畫到時才載入，所以只有實際顯示過的項目會佔用資源。

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

use crate::shell::w;

/// 快取上限；超過就整個清掉重來，避免長時間執行後無限成長
const MAX_ENTRIES: usize = 800;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
/// 這些副檔名每個檔案的圖示都不同，要以完整路徑為 key
const PER_FILE_EXT: [&str; 8] = ["exe", "lnk", "url", "ico", "cpl", "msc", "scr", "appref-ms"];

thread_local! {
    static CACHE: RefCell<HashMap<(String, bool), HICON>> = RefCell::new(HashMap::new());
}

/// 取得檔案的圖示（`large` = 32px 系列，否則 16px 系列）。失敗回傳 null。
/// 回傳的 HICON 由快取持有，呼叫端不可 DestroyIcon。
pub fn get(path: &str, large: bool) -> HICON {
    // 一般文件以副檔名為 key（所有 .pdf 共用一個圖示）
    let ext = Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    let by_ext = ext.as_deref().filter(|e| {
        !PER_FILE_EXT.contains(e)
            && !is_shell_path(path)
            && indexed(path).is_none()
            && !Path::new(path).is_dir()
    });
    let key = match by_ext {
        Some(e) => (format!("*.{e}"), large),
        None => (path.to_lowercase(), large),
    };
    CACHE.with(|c| {
        let mut cache = c.borrow_mut();
        if let Some(icon) = cache.get(&key) {
            return *icon;
        }
        if cache.len() >= MAX_ENTRIES {
            destroy_all(&mut cache);
        }
        let icon = unsafe { load(path, by_ext.is_some(), large) };
        cache.insert(key, icon);
        icon
    })
}

/// DPI 改變時清空，之後會以新的尺寸重新載入
pub fn clear() {
    CACHE.with(|c| destroy_all(&mut c.borrow_mut()));
}

fn destroy_all(cache: &mut HashMap<(String, bool), HICON>) {
    for (_, icon) in cache.drain() {
        if !icon.is_null() {
            unsafe { DestroyIcon(icon) };
        }
    }
}

/// 「檔案,索引」形式的圖示來源（例如 `C:\Windows\System32\foo.dll,0`）
fn indexed(path: &str) -> Option<(&str, i32)> {
    let (file, index) = path.rsplit_once(',')?;
    Some((file, index.trim().parse().ok()?))
}

/// 直接從 exe / dll / cpl 的資源取第 `index` 個圖示
unsafe fn extract(file: &str, index: i32, large: bool) -> HICON {
    let mut icon: HICON = null_mut();
    let (pl, ps): (*mut HICON, *mut HICON) = if large {
        (&mut icon, null_mut())
    } else {
        (null_mut(), &mut icon)
    };
    ExtractIconExW(w(file).as_ptr(), index, pl, ps, 1);
    icon
}

/// shell:AppsFolder\… 這類 Shell 命名空間的項目（不是檔案）
fn is_shell_path(path: &str) -> bool {
    path.len() > 6 && path[..6].eq_ignore_ascii_case("shell:")
}

unsafe fn load(path: &str, by_ext: bool, large: bool) -> HICON {
    let size = if large {
        SHGFI_LARGEICON
    } else {
        SHGFI_SMALLICON
    };
    if is_shell_path(path) {
        return crate::shell::shell_item_info(path, SHGFI_ICON | size)
            .map_or(null_mut(), |sfi| sfi.hIcon);
    }
    if let Some((file, index)) = indexed(path) {
        return extract(file, index, large);
    }
    // 控制台元件（.cpl）：Shell 只會給所有 .cpl 共用的通用圖示，改取檔案自己的第一個圖示
    if path.to_lowercase().ends_with(".cpl") {
        let icon = extract(path, 0, large);
        if !icon.is_null() {
            return icon;
        }
    }
    let mut sfi: SHFILEINFOW = zeroed();
    // by_ext：只依副檔名查圖示，不去碰檔案本身（快，也不會卡在網路磁碟上）
    let (attrs, flags) = if by_ext {
        (
            FILE_ATTRIBUTE_NORMAL,
            SHGFI_ICON | size | SHGFI_USEFILEATTRIBUTES,
        )
    } else {
        (0, SHGFI_ICON | size)
    };
    let ok = SHGetFileInfoW(
        w(path).as_ptr(),
        attrs,
        &mut sfi,
        size_of::<SHFILEINFOW>() as u32,
        flags,
    );
    if ok == 0 {
        extract(path, 0, large) // Shell 不給的（少數系統程式）再直接從檔案取一次
    } else {
        sfi.hIcon
    }
}
