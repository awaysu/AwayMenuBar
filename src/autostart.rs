//! 開機自動啟動：HKCU\Software\Microsoft\Windows\CurrentVersion\Run

use std::ffi::c_void;

use windows_sys::Win32::System::Registry::*;

use crate::shell::{reg_get_string, w, APP_NAME};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn enabled() -> bool {
    reg_get_string(HKEY_CURRENT_USER, RUN_KEY, Some(APP_NAME)).is_some()
}

/// 回傳是否成功
pub fn set(on: bool) -> bool {
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else {
                return false;
            };
            let data = w(&format!("\"{}\"", exe.display()));
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                w(RUN_KEY).as_ptr(),
                w(APP_NAME).as_ptr(),
                REG_SZ,
                data.as_ptr() as *const c_void,
                (data.len() * 2) as u32,
            ) == 0
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, w(RUN_KEY).as_ptr(), w(APP_NAME).as_ptr()) == 0
        }
    }
}
