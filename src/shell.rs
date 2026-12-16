//! Win32 / Shell 小工具：字串轉換、登錄檔、檔案挑選、啟動程式、DWM 與主題。

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::HFONT;
use windows_sys::Win32::Storage::FileSystem::SearchPathW;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::config::Item;
use crate::localization::t;

pub const APP_NAME: &str = "AwayMenuBar";

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
pub const DWMWA_BORDER_COLOR: u32 = 34;
/// Windows 11 標準圓角（約 8px）
pub const DWMWCP_ROUND: u32 = 2;
/// Windows 11 小圓角（約 4px）
pub const DWMWCP_ROUNDSMALL: u32 = 3;

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const c_void, size: u32) -> i32;
}

#[link(name = "uxtheme")]
extern "system" {
    fn SetWindowTheme(hwnd: HWND, app_name: *const u16, id_list: *const u16) -> i32;
}

pub unsafe fn dwm_set(hwnd: HWND, attr: u32, value: u32) {
    DwmSetWindowAttribute(hwnd, attr, &value as *const u32 as *const c_void, 4);
}

pub unsafe fn set_window_theme(hwnd: HWND, name: &str) {
    SetWindowTheme(hwnd, w(name).as_ptr(), null());
}

/// 讓 Common Controls 可以套用深色主題（uxtheme 未公開的 SetPreferredAppMode，序號 135）。
/// 失敗時只是對話框內的控制項維持淺色，不影響功能。
pub unsafe fn allow_dark_mode() {
    let lib = LoadLibraryW(w("uxtheme.dll").as_ptr());
    if lib.is_null() {
        return;
    }
    if let Some(f) = GetProcAddress(lib, 135usize as *const u8) {
        let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
        set_preferred_app_mode(1); // AllowDark：跟隨系統
    }
}

pub unsafe fn hinstance() -> HINSTANCE {
    GetModuleHandleW(null())
}

/// Rust 字串 → 以 NUL 結尾的 UTF-16
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 緩衝區（到第一個 NUL 為止）→ Rust 字串
pub fn from_w(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

unsafe fn from_pwstr(p: *const u16) -> String {
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn msg_box(owner: HWND, text: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(owner, w(text).as_ptr(), w(APP_NAME).as_ptr(), flags) }
}

/// 展開 %SystemRoot% 這類環境變數
pub fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut buf = [0u16; 2048];
    let n = unsafe { ExpandEnvironmentStringsW(w(s).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 || n as usize > buf.len() {
        s.to_string()
    } else {
        from_w(&buf)
    }
}

/// 在 PATH 中找執行檔，回傳完整路徑
pub fn search_path(exe: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let n = unsafe {
        SearchPathW(
            null(),
            w(exe).as_ptr(),
            null(),
            buf.len() as u32,
            buf.as_mut_ptr(),
            null_mut(),
        )
    };
    (n > 0 && (n as usize) < buf.len()).then(|| from_w(&buf))
}

pub fn known_folder(id: &GUID) -> Option<String> {
    unsafe {
        let mut p: *mut u16 = null_mut();
        if SHGetKnownFolderPath(id, 0, null_mut(), &mut p) >= 0 && !p.is_null() {
            let s = from_pwstr(p);
            CoTaskMemFree(p as *const c_void);
            Some(s)
        } else {
            None
        }
    }
}

// ───────────── Shell 命名空間（shell:AppsFolder\… 這類不是檔案的項目） ─────────────

/// 查詢 Shell 項目的資訊（`flags` 會加上 SHGFI_PIDL）。`path` 解析不了時回傳 None。
pub unsafe fn shell_item_info(path: &str, flags: u32) -> Option<SHFILEINFOW> {
    let mut pidl: *mut c_void = null_mut();
    if SHParseDisplayName(w(path).as_ptr(), null_mut(), &mut pidl, 0, null_mut()) < 0
        || pidl.is_null()
    {
        return None;
    }
    let mut sfi: SHFILEINFOW = zeroed();
    let ok = SHGetFileInfoW(
        pidl as *const u16,
        0,
        &mut sfi,
        size_of::<SHFILEINFOW>() as u32,
        flags | SHGFI_PIDL,
    );
    CoTaskMemFree(pidl as *const c_void);
    (ok != 0).then_some(sfi)
}

/// Shell 項目顯示的名稱（例如 shell:AppsFolder\MSEdge → Microsoft Edge）
pub fn shell_display_name(path: &str) -> Option<String> {
    let sfi = unsafe { shell_item_info(path, SHGFI_DISPLAYNAME)? };
    let name = from_w(&sfi.szDisplayName);
    (!name.is_empty()).then_some(name)
}

// ───────────── 登錄檔 ─────────────

pub fn reg_get_string(root: HKEY, sub: &str, name: Option<&str>) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let name_w = name.map(w);
    let r = unsafe {
        RegGetValueW(
            root,
            w(sub).as_ptr(),
            name_w.as_ref().map_or(null(), |v| v.as_ptr()),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
        )
    };
    (r == 0).then(|| from_w(&buf))
}

pub fn reg_get_dword(root: HKEY, sub: &str, name: &str) -> Option<u32> {
    let mut val = 0u32;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            root,
            w(sub).as_ptr(),
            w(name).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut val as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    (r == 0).then_some(val)
}

// ───────────── 挑選檔案 / 資料夾 ─────────────

pub fn pick_file(
    owner: HWND,
    title: &str,
    filter: &str,
    initial_dir: Option<&str>,
) -> Option<String> {
    unsafe {
        let mut buf = [0u16; 2048];
        let title_w = w(title);
        let filter_w = w(filter);
        let dir_w = initial_dir.map(w);
        let mut ofn: OPENFILENAMEW = zeroed();
        ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = filter_w.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title_w.as_ptr();
        ofn.lpstrInitialDir = dir_w.as_ref().map_or(null(), |v| v.as_ptr());
        // OFN_NODEREFERENCELINKS：選到捷徑 (.lnk) 時保留捷徑本身
        ofn.Flags = OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NODEREFERENCELINKS;
        (GetOpenFileNameW(&mut ofn) != 0).then(|| from_w(&buf))
    }
}

pub fn pick_folder(owner: HWND, title: &str) -> Option<String> {
    unsafe {
        let title_w = w(title);
        let mut bi: BROWSEINFOW = zeroed();
        bi.hwndOwner = owner;
        bi.lpszTitle = title_w.as_ptr();
        bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let pidl = SHBrowseForFolderW(&bi);
        if pidl.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr()) != 0;
        CoTaskMemFree(pidl as *const c_void);
        ok.then(|| from_w(&buf))
    }
}

/// 「新增程式」用的檔案挑選：從開始功能表的程式資料夾開始
pub fn pick_program(owner: HWND) -> Option<String> {
    pick_file(
        owner,
        t("選擇程式或捷徑", "Choose a program or shortcut"),
        t(
            "程式與捷徑 (*.exe;*.lnk;*.bat;*.cmd;*.msc;*.url)\0*.exe;*.lnk;*.bat;*.cmd;*.msc;*.url\0所有檔案 (*.*)\0*.*\0",
            "Programs and shortcuts (*.exe;*.lnk;*.bat;*.cmd;*.msc;*.url)\0*.exe;*.lnk;*.bat;*.cmd;*.msc;*.url\0All files (*.*)\0*.*\0",
        ),
        Some(&expand_env(r"%ProgramData%\Microsoft\Windows\Start Menu\Programs")),
    )
}

/// 「新增檔案」用的檔案挑選：任何檔案
pub fn pick_document(owner: HWND) -> Option<String> {
    pick_file(
        owner,
        t("選擇檔案", "Choose a file"),
        t("所有檔案 (*.*)\0*.*\0", "All files (*.*)\0*.*\0"),
        None,
    )
}

// ───────────── 啟動 ─────────────

pub unsafe fn launch(owner: HWND, item: &Item) {
    let path = expand_env(&item.path);
    let p = Path::new(&path);
    // 程式以自己所在的資料夾當工作目錄
    let dir = if p.is_file() {
        p.parent().map(|d| w(&d.to_string_lossy()))
    } else {
        None
    };
    let args = (!item.args.is_empty()).then(|| w(&expand_env(&item.args)));
    let r = ShellExecuteW(
        owner,
        null(),
        w(&path).as_ptr(),
        args.as_ref().map_or(null(), |v| v.as_ptr()),
        dir.as_ref().map_or(null(), |v| v.as_ptr()),
        SW_SHOWNORMAL as _,
    );
    if r as isize <= 32 {
        let text = format!(
            "{} {}\n{}",
            t("無法開啟：", "Could not open:"),
            item.name,
            path
        );
        msg_box(owner, &text, MB_ICONERROR);
    }
}

// ───────────── 子控制項 ─────────────

#[allow(clippy::too_many_arguments)]
pub unsafe fn ctl(
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    id: i32,
    font: HFONT,
) -> HWND {
    let h = CreateWindowExW(
        ex_style,
        w(class).as_ptr(),
        w(text).as_ptr(),
        WS_CHILD | WS_VISIBLE | style,
        x,
        y,
        cx,
        cy,
        parent,
        id as isize as HMENU,
        hinstance(),
        null(),
    );
    SendMessageW(h, WM_SETFONT, font as usize, 1);
    h
}

// ───────────── 檔案總管的「常用」（快速存取） ─────────────

#[link(name = "shell32")]
extern "system" {
    fn SHParseDisplayName(
        name: *const u16,
        bind_ctx: *mut c_void,
        pidl: *mut *mut c_void,
        attrs_in: u32,
        attrs_out: *mut u32,
    ) -> i32;
    fn SHBindToObject(
        parent: *mut c_void,
        pidl: *const c_void,
        bind_ctx: *mut c_void,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "shlwapi")]
extern "system" {
    fn StrRetToBufW(strret: *mut c_void, pidl: *const c_void, buf: *mut u16, len: u32) -> i32;
}

/// 檔案總管「常用」的 Shell 位置
pub const QUICK_ACCESS: &str = "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";
const IID_ISHELLFOLDER: GUID = GUID {
    data1: 0x000214E6,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

/// COM 物件 vtable 的第 `index` 個方法
unsafe fn vtable_fn(obj: *mut c_void, index: usize) -> *const c_void {
    *(*(obj as *const *const *const c_void)).add(index)
}

unsafe fn com_release(obj: *mut c_void) {
    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    std::mem::transmute::<*const c_void, Release>(vtable_fn(obj, 2))(obj);
}

/// 列出檔案總管「常用」裡的項目（釘選 / 常用的資料夾與最近使用的檔案）：(名稱, 路徑)。
/// 只回傳檔案系統上的項目。需要已初始化 COM（UI 執行緒）。
pub fn quick_access(max: usize) -> Vec<(String, String)> {
    type EnumObjects = unsafe extern "system" fn(*mut c_void, HWND, u32, *mut *mut c_void) -> i32;
    type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> i32;
    type GetDisplayNameOf =
        unsafe extern "system" fn(*mut c_void, *const c_void, u32, *mut c_void) -> i32;
    const SHCONTF_FOLDERS_AND_FILES: u32 = 0x20 | 0x40;
    const SHGDN_NORMAL: u32 = 0;
    const SHGDN_FORPARSING: u32 = 0x8000;

    let mut out = Vec::new();
    unsafe {
        let mut root: *mut c_void = null_mut();
        if SHParseDisplayName(
            w(QUICK_ACCESS).as_ptr(),
            null_mut(),
            &mut root,
            0,
            null_mut(),
        ) != 0
        {
            return out;
        }
        let mut folder: *mut c_void = null_mut();
        let bound = SHBindToObject(null_mut(), root, null_mut(), &IID_ISHELLFOLDER, &mut folder);
        CoTaskMemFree(root);
        if bound != 0 || folder.is_null() {
            return out;
        }
        let mut list: *mut c_void = null_mut();
        let enum_objects: EnumObjects = std::mem::transmute(vtable_fn(folder, 4));
        if enum_objects(folder, null_mut(), SHCONTF_FOLDERS_AND_FILES, &mut list) == 0
            && !list.is_null()
        {
            let next: Next = std::mem::transmute(vtable_fn(list, 3));
            let display_name: GetDisplayNameOf = std::mem::transmute(vtable_fn(folder, 11));
            let name_of = |pidl: *const c_void, flags: u32| {
                let mut strret = [0u64; 40]; // STRRET（272 bytes），以 u64 對齊
                let mut buf = [0u16; 1024];
                let p = strret.as_mut_ptr() as *mut c_void;
                (display_name(folder, pidl, flags, p) == 0
                    && StrRetToBufW(p, pidl, buf.as_mut_ptr(), buf.len() as u32) == 0)
                    .then(|| from_w(&buf))
            };
            while out.len() < max {
                let mut pidl: *mut c_void = null_mut();
                let mut fetched = 0u32;
                if next(list, 1, &mut pidl, &mut fetched) != 0 || pidl.is_null() {
                    break;
                }
                if let (Some(name), Some(path)) =
                    (name_of(pidl, SHGDN_NORMAL), name_of(pidl, SHGDN_FORPARSING))
                {
                    // 只要檔案系統路徑（C:\… 或 \\server\…）
                    if path.get(1..3) == Some(":\\") || path.starts_with("\\\\") {
                        out.push((name, path));
                    }
                }
                CoTaskMemFree(pidl);
            }
            com_release(list);
        }
        com_release(folder);
    }
    out
}
