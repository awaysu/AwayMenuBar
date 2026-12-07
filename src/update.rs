//! 檢查更新：只在使用者於「關於」視窗按下按鈕時才連線到 awaysu.cc，
//! 送出的只有程式代號、平台與目前版本。

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Networking::WinHttp::*;

use crate::shell::w;

const HOST: &str = "www.awaysu.cc";
const APP_ID: &str = "awaymenubar";
pub const DOWNLOAD_PAGE: &str = "https://www.awaysu.cc/software/awaymenubar";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct UpdateInfo {
    pub latest: String,
    pub newer: bool,
    pub page_url: String,
}

/// "1.0.4" → [1, 0, 4]（`-`、`+` 之後的部分忽略）
fn parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

fn is_newer(latest: &str, current: &str) -> bool {
    let (mut a, mut b) = (parts(latest), parts(current));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

fn parse(body: &str) -> Result<UpdateInfo, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    if v.get("ok").and_then(|o| o.as_bool()) != Some(true) {
        let msg = Some(text("message"))
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| text("error"));
        return Err(msg);
    }
    let latest = text("latest_version");
    if latest.is_empty() {
        return Err("missing latest_version".into());
    }
    // 只接受 https 的下載頁，其餘一律用已知的網址
    let page_url = Some(text("page_url"))
        .filter(|u| u.starts_with("https://"))
        .unwrap_or_else(|| DOWNLOAD_PAGE.to_string());
    Ok(UpdateInfo {
        newer: is_newer(&latest, VERSION),
        latest,
        page_url,
    })
}

/// 關閉 WinHTTP handle 的守衛
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

unsafe fn http_get(path: &str) -> Result<String, String> {
    let fail = |what: &str| format!("{what} ({})", std::io::Error::last_os_error());
    let agent = w(&format!("AwayMenuBar/{VERSION}"));
    let session = Handle(WinHttpOpen(
        agent.as_ptr(),
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        null(),
        null(),
        0,
    ));
    if session.0.is_null() {
        return Err(fail("WinHttpOpen"));
    }
    WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000);
    let connect = Handle(WinHttpConnect(session.0, w(HOST).as_ptr(), 443, 0));
    if connect.0.is_null() {
        return Err(fail("WinHttpConnect"));
    }
    let request = Handle(WinHttpOpenRequest(
        connect.0,
        w("GET").as_ptr(),
        w(path).as_ptr(),
        null(),
        null(),
        null(),
        WINHTTP_FLAG_SECURE,
    ));
    if request.0.is_null() {
        return Err(fail("WinHttpOpenRequest"));
    }
    if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
        || WinHttpReceiveResponse(request.0, null_mut()) == 0
    {
        return Err(fail("request"));
    }
    let mut body = Vec::new();
    loop {
        let mut available = 0u32;
        if WinHttpQueryDataAvailable(request.0, &mut available) == 0 || available == 0 {
            break;
        }
        let mut chunk = vec![0u8; available as usize];
        let mut read = 0u32;
        if WinHttpReadData(
            request.0,
            chunk.as_mut_ptr() as *mut c_void,
            available,
            &mut read,
        ) == 0
            || read == 0
        {
            break;
        }
        body.extend_from_slice(&chunk[..read as usize]);
        if body.len() > 1 << 20 {
            break; // 回應不該這麼大
        }
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// 向網站查詢最新版本（會阻塞；請在背景執行緒呼叫）
pub fn check() -> Result<UpdateInfo, String> {
    let path = format!(
        "/software/api.php?action=check_update&app={APP_ID}&platform=windows&version={VERSION}"
    );
    parse(&unsafe { http_get(&path) }?)
}
