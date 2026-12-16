//! Windows 開始功能表「最常使用」的資料來源：登錄檔的 UserAssist。
//! HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{CEBFF5CD-…}\Count
//! 每個值的名稱是 ROT13 編碼的程式路徑（或 App ID），資料的第 4～7 位元組是執行次數、
//! 第 60～67 位元組是最後執行時間（FILETIME）。
//! 「讓 Windows 追蹤應用程式啟動」關閉時沒有資料，回傳空清單。

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::System::Registry::*;

use crate::config::Item;
use crate::shell::{from_w, known_folder, shell_display_name, w};

/// 執行檔（.exe）的啟動紀錄
const EXE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}\Count";
/// 這些字出現在檔名裡的多半是安裝 / 移除 / 更新程式，不算「常用」
const SKIP_WORDS: [&str; 5] = ["setup", "unins", "install", "update", "uninst"];

struct Entry {
    name: String,
    count: u32,
    last_run: u64,
}

/// 最常執行的程式（次數多的在前），最多 `limit` 個，只列出還找得到的
pub fn most_used(limit: usize) -> Vec<Item> {
    let mut entries = read_entries();
    entries.sort_by(|a, b| b.count.cmp(&a.count).then(b.last_run.cmp(&a.last_run)));
    let own = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_lowercase());
    let mut out: Vec<Item> = Vec::new();
    for e in entries {
        if out.len() >= limit {
            break;
        }
        if e.count == 0 || e.name.starts_with("UEME_") {
            continue;
        }
        let Some(item) = to_item(&e.name) else {
            continue;
        };
        if own.as_deref() == Some(item.path.to_lowercase().as_str()) {
            continue;
        }
        let duplicate = out.iter().any(|i| {
            i.same_target(&item) || i.name.eq_ignore_ascii_case(&item.name)
        });
        if !duplicate {
            out.push(item);
        }
    }
    out
}

fn read_entries() -> Vec<Entry> {
    let mut out = Vec::new();
    unsafe {
        let mut key: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w(EXE_KEY).as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return out;
        }
        let mut index = 0;
        loop {
            let mut name = [0u16; 1024];
            let mut name_len = name.len() as u32;
            let mut data = [0u8; 128];
            let mut data_len = data.len() as u32;
            let mut kind = 0u32;
            let r = RegEnumValueW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut data_len,
            );
            index += 1;
            if r == 259 {
                break; // ERROR_NO_MORE_ITEMS
            }
            if r != 0 || kind != REG_BINARY || data_len < 68 {
                continue;
            }
            let count = u32::from_le_bytes(data[4..8].try_into().unwrap());
            let last_run = u64::from_le_bytes(data[60..68].try_into().unwrap());
            out.push(Entry {
                name: rot13(&String::from_utf16_lossy(&name[..name_len as usize])),
                count,
                last_run,
            });
        }
        RegCloseKey(key);
    }
    out
}

fn rot13(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a'..='z' => (((c as u8 - b'a' + 13) % 26) + b'a') as char,
            'A'..='Z' => (((c as u8 - b'A' + 13) % 26) + b'A') as char,
            _ => c,
        })
        .collect()
}

/// UserAssist 的名稱 → 可啟動的項目
fn to_item(name: &str) -> Option<Item> {
    if !name.contains('\\') {
        // App ID（例如 MSEdge、Microsoft.Windows.Explorer）：從「應用程式」資料夾啟動
        let path = format!(r"shell:AppsFolder\{name}");
        let display = shell_display_name(&path)?;
        return Some(Item::new(&display, path));
    }
    let path = resolve_known_folder(name)?;
    let p = Path::new(&path);
    let is_exe = p
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !is_exe || !p.is_file() {
        return None;
    }
    let stem = p.file_stem()?.to_string_lossy().into_owned();
    let lower = stem.to_lowercase();
    if SKIP_WORDS.iter().any(|w| lower.contains(w)) {
        return None;
    }
    let name = file_description(&path)
        .filter(|d| d.chars().count() <= 32 && !d.contains(':'))
        .unwrap_or(stem);
    Some(Item::new(&name, path))
}

/// 開頭是 {已知資料夾 GUID} 的路徑換成實際路徑
fn resolve_known_folder(name: &str) -> Option<String> {
    let Some(rest) = name.strip_prefix('{') else {
        return Some(name.to_string());
    };
    let (guid, tail) = rest.split_once('}')?;
    let hex: String = guid.chars().filter(|c| *c != '-').collect();
    let id = GUID::from_u128(u128::from_str_radix(&hex, 16).ok()?);
    Some(format!("{}{}", known_folder(&id)?, tail))
}

/// 執行檔的「檔案描述」（例如 notepad.exe → 記事本）
fn file_description(path: &str) -> Option<String> {
    unsafe {
        let file = w(path);
        let size = GetFileVersionInfoSizeW(file.as_ptr(), null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(file.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let block = data.as_ptr() as *const c_void;
        // 第一個語言 / 字碼頁
        let mut p: *mut c_void = null_mut();
        let mut len = 0u32;
        let ok = VerQueryValueW(
            block,
            w(r"\VarFileInfo\Translation").as_ptr(),
            &mut p,
            &mut len,
        );
        if ok == 0 || (len as usize) < size_of::<[u16; 2]>() {
            return None;
        }
        let [lang, codepage] = *(p as *const [u16; 2]);
        let sub = format!(r"\StringFileInfo\{lang:04x}{codepage:04x}\FileDescription");
        let mut text: *mut c_void = zeroed();
        if VerQueryValueW(block, w(&sub).as_ptr(), &mut text, &mut len) == 0 || len == 0 {
            return None;
        }
        let chars = std::slice::from_raw_parts(text as *const u16, len as usize);
        let s = from_w(chars).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}
