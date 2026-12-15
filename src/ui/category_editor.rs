//! 連結編輯視窗：左邊是程式 / 文件選單最上面的連結清單，右邊操作按鈕。
//! 程式：程式或捷徑。文件：檔案或資料夾。最多 `MAX_LINKS` 個，所有變更立即存檔。
//! 內建類別不會出現在這裡。

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::zeroed;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::item_editor::{prompt, Field};
use super::{apply_theme, create_dialog, dialog_msg, register_class};
use crate::app::app;
use crate::config::{file_label, Item, Kind, MAX_LINKS};
use crate::dpi::scale;
use crate::icon_cache;
use crate::localization::{is_english, t};
use crate::shell::*;

const CLASS: &str = "AwayMenuBarEditor";
const ID_CANCEL: i32 = 2;
const ID_TREE: i32 = 100;
/// 程式：新增程式；文件：新增檔案
const ID_ADD: i32 = 101;
/// 文件：新增資料夾
const ID_ADD_FOLDER: i32 = 102;
const ID_EDIT: i32 = 104;
const ID_REMOVE: i32 = 105;
const ID_UP: i32 = 106;
const ID_DOWN: i32 = 107;
const ID_COUNT: i32 = 110;
/// 右側按鈕由上到下的順序
const SIDE_BUTTONS: [i32; 6] = [ID_ADD, ID_ADD_FOLDER, ID_EDIT, ID_REMOVE, ID_UP, ID_DOWN];

// TreeView（自行定義，避免依賴 crate 版本間的型別差異）。這裡當成單層清單用。
const TVM_DELETEITEM: u32 = 0x1101;
const TVM_SETIMAGELIST: u32 = 0x1109;
const TVM_GETNEXTITEM: u32 = 0x110A;
const TVM_SELECTITEM: u32 = 0x110B;
const TVM_SETITEMHEIGHT: u32 = 0x111B;
const TVM_INSERTITEMW: u32 = 0x1132;
const TVM_GETITEMW: u32 = 0x113E;
const TVGN_CARET: usize = 9;
const TVIF_TEXT: u32 = 0x01;
const TVIF_IMAGE: u32 = 0x02;
const TVIF_PARAM: u32 = 0x04;
const TVIF_SELECTEDIMAGE: u32 = 0x20;
/// SHOWSELALWAYS | FULLROWSELECT（單層，不畫展開按鈕與連接線）
const TVS_STYLE: u32 = 0x0020 | 0x1000;
const TVI_ROOT: isize = -0x10000;
const TVI_LAST: isize = -0x0FFFE;
const NM_DBLCLK: u32 = -3i32 as u32;
const TVN_SELCHANGEDW: u32 = -451i32 as u32;
const ILC_MASK_COLOR32: u32 = 0x0001 | 0x0020;

#[link(name = "comctl32")]
extern "system" {
    fn ImageList_Create(cx: i32, cy: i32, flags: u32, initial: i32, grow: i32) -> *mut c_void;
    fn ImageList_ReplaceIcon(list: *mut c_void, index: i32, icon: HICON) -> i32;
    fn ImageList_Destroy(list: *mut c_void) -> i32;
}

#[repr(C)]
struct TvItem {
    mask: u32,
    h_item: isize,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_max: i32,
    image: i32,
    selected_image: i32,
    children: i32,
    lparam: isize,
}

#[repr(C)]
struct TvInsert {
    parent: isize,
    insert_after: isize,
    item: TvItem,
}

#[repr(C)]
struct NmHdr {
    hwnd_from: HWND,
    id_from: usize,
    code: u32,
}

thread_local! {
    /// 重建清單的期間忽略選取變更通知
    static REFRESHING: Cell<bool> = const { Cell::new(false) };
}

fn title(kind: Kind) -> String {
    let what = match kind {
        Kind::Programs => t("程式", "Programs"),
        Kind::Documents => t("文件", "Documents"),
    };
    format!("{}{}", t("編輯連結：", "Edit links: "), what)
}

pub unsafe fn open(owner: HWND, kind: Kind) {
    let old = app(|a| a.editor);
    if !old.is_null() {
        DestroyWindow(old);
    }
    register_class(CLASS, Some(wnd_proc));
    let dpi = app(|a| {
        a.editor_kind = kind;
        a.dpi
    });
    let hwnd = create_dialog(
        CLASS,
        &title(kind),
        owner,
        scale(560, dpi),
        scale(420, dpi),
        true,
    );
    if hwnd.is_null() {
        return;
    }
    app(|a| a.editor = hwnd);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(GetDlgItem(hwnd, ID_TREE));
}

fn kind() -> Kind {
    app(|a| a.editor_kind)
}

unsafe fn create_controls(hwnd: HWND) {
    let (dpi, font, kind) = app(|a| (a.dpi, a.fonts.ui, a.editor_kind));
    let tree = ctl(
        hwnd,
        "SysTreeView32",
        "",
        TVS_STYLE | WS_TABSTOP,
        WS_EX_CLIENTEDGE,
        0,
        0,
        0,
        0,
        ID_TREE,
        font,
    );
    SendMessageW(tree, TVM_SETITEMHEIGHT, scale(24, dpi) as usize, 0);
    let add = match kind {
        Kind::Programs => t("＋ 新增程式…", "＋ Add program…"),
        Kind::Documents => t("＋ 新增檔案…", "＋ Add file…"),
    };
    let mut labels = vec![(ID_ADD, add)];
    if kind == Kind::Documents {
        labels.push((ID_ADD_FOLDER, t("＋ 新增資料夾…", "＋ Add folder…")));
    }
    labels.extend([
        (ID_EDIT, t("編輯…", "Edit…")),
        (ID_REMOVE, t("移除", "Remove")),
        (ID_UP, t("↑ 上移", "↑ Move up")),
        (ID_DOWN, t("↓ 下移", "↓ Move down")),
        (ID_CANCEL, t("關閉", "Close")),
    ]);
    for (id, text) in labels {
        ctl(hwnd, "BUTTON", text, WS_TABSTOP, 0, 0, 0, 0, 0, id, font);
    }
    ctl(hwnd, "STATIC", "", 0, 0, 0, 0, 0, 0, ID_COUNT, font);
    layout(hwnd);
    apply_theme(hwnd);
    refresh(hwnd, Some(0));
}

/// 依視窗大小排列控制項：清單約佔 70%，視窗變大時主要加大清單
unsafe fn layout(hwnd: HWND) {
    let dpi = app(|a| a.dpi);
    let s = |v| scale(v, dpi);
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (cw, ch, pad) = (rc.right, rc.bottom, s(12));
    let (button_h, gap) = (s(32), s(6));
    let side_w = ((cw - pad * 3) * 30 / 100).clamp(s(150), s(200));
    let side_x = cw - pad - side_w;
    let bottom_y = ch - pad - button_h;

    let place = |id: i32, x: i32, y: i32, w: i32, h: i32| {
        let child = GetDlgItem(hwnd, id);
        if !child.is_null() {
            MoveWindow(child, x, y, w, h, 1);
        }
        !child.is_null()
    };
    place(ID_TREE, pad, pad, side_x - pad * 2, bottom_y - pad * 2);
    let mut y = pad;
    for id in SIDE_BUTTONS {
        if place(id, side_x, y, side_w, button_h) {
            y += button_h + gap;
        }
    }
    place(ID_COUNT, pad, bottom_y + s(6), side_x - pad * 2, s(24));
    place(ID_CANCEL, cw - pad - s(96), bottom_y, s(96), button_h);
}

// ───────────────────────── 清單 ─────────────────────────

unsafe fn tree_insert(tree: HWND, text: &str, image: i32, lparam: isize) -> isize {
    let mut text_w = w(text);
    let mut ins: TvInsert = zeroed();
    ins.parent = TVI_ROOT;
    ins.insert_after = TVI_LAST;
    ins.item.mask = TVIF_TEXT | TVIF_PARAM | TVIF_IMAGE | TVIF_SELECTEDIMAGE;
    ins.item.text = text_w.as_mut_ptr();
    ins.item.image = image;
    ins.item.selected_image = image;
    ins.item.lparam = lparam;
    SendMessageW(tree, TVM_INSERTITEMW, 0, &ins as *const TvInsert as isize)
}

/// 依設定重建清單，並選取第 `sel` 個（超出範圍就選最後一個）
unsafe fn refresh(hwnd: HWND, sel: Option<usize>) {
    let tree = GetDlgItem(hwnd, ID_TREE);
    let (links, dpi): (Vec<Item>, i32) = app(|a| (a.cfg.links(a.editor_kind).clone(), a.dpi));

    let size = scale(16, dpi);
    let images = ImageList_Create(size, size, ILC_MASK_COLOR32, 16, 16);

    REFRESHING.with(|r| r.set(true));
    SendMessageW(tree, WM_SETREDRAW, 0, 0);
    SendMessageW(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    let old_images = SendMessageW(tree, TVM_SETIMAGELIST, 0, images as isize);
    if old_images != 0 {
        ImageList_Destroy(old_images as *mut c_void);
    }
    let sel = sel.map(|i| i.min(links.len().saturating_sub(1)));
    let mut sel_handle = 0;
    for (i, it) in links.iter().enumerate() {
        let icon = icon_cache::get(&expand_env(it.icon_source()), false);
        let image = if icon.is_null() {
            -1
        } else {
            ImageList_ReplaceIcon(images, -1, icon)
        };
        let label = format!("{}  —  {}", it.name, it.path);
        let h = tree_insert(tree, &label, image, i as isize);
        if sel == Some(i) {
            sel_handle = h;
        }
    }
    SendMessageW(tree, WM_SETREDRAW, 1, 0);
    if sel_handle != 0 {
        SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, sel_handle);
    }
    REFRESHING.with(|r| r.set(false));
    InvalidateRect(tree, null(), 1);
    let count = format!("{} / {MAX_LINKS}", links.len());
    SetWindowTextW(GetDlgItem(hwnd, ID_COUNT), w(&count).as_ptr());
    update_buttons(hwnd);
}

unsafe fn selection(hwnd: HWND) -> Option<usize> {
    let tree = GetDlgItem(hwnd, ID_TREE);
    let h = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_CARET, 0);
    if h == 0 {
        return None;
    }
    let mut it: TvItem = zeroed();
    it.mask = TVIF_PARAM;
    it.h_item = h;
    SendMessageW(tree, TVM_GETITEMW, 0, &mut it as *mut TvItem as isize);
    Some(it.lparam as usize)
}

/// 依選取狀態啟用 / 停用右側按鈕
unsafe fn update_buttons(hwnd: HWND) {
    let sel = selection(hwnd);
    let count = app(|a| a.cfg.links(a.editor_kind).len());
    let states = [
        (ID_ADD, count < MAX_LINKS),
        (ID_ADD_FOLDER, count < MAX_LINKS),
        (ID_EDIT, sel.is_some()),
        (ID_REMOVE, sel.is_some()),
        (ID_UP, sel.is_some_and(|i| i > 0)),
        (ID_DOWN, sel.is_some_and(|i| i + 1 < count)),
    ];
    for (id, enabled) in states {
        let button = GetDlgItem(hwnd, id);
        if !button.is_null() {
            EnableWindow(button, enabled as i32);
        }
    }
}

// ───────────────────────── 操作 ─────────────────────────

/// 修改目前種類的連結清單並存檔
fn edit_links<R>(f: impl FnOnce(&mut Vec<Item>) -> R) -> R {
    app(|a| {
        let kind = a.editor_kind;
        let r = f(a.cfg.links_mut(kind));
        a.cfg.save();
        r
    })
}

/// 程式名稱：檔名不含副檔名
fn file_stem(path: &str) -> String {
    let p = Path::new(path);
    p.file_stem()
        .or_else(|| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// 新增一個連結；已經有同一個目標就只選取它
unsafe fn add(hwnd: HWND, folder: bool) {
    let picked = match kind() {
        Kind::Programs => pick_program(hwnd).map(|p| (file_stem(&p), p)),
        Kind::Documents if folder => {
            pick_folder(hwnd, t("選擇資料夾", "Choose a folder")).map(|p| (file_label(&p), p))
        }
        Kind::Documents => pick_document(hwnd).map(|p| (file_label(&p), p)),
    };
    let Some((name, path)) = picked else { return };
    let item = Item::new(&name, path);
    let index = edit_links(|links| {
        if let Some(i) = links.iter().position(|i| i.same_target(&item)) {
            return Some(i);
        }
        (links.len() < MAX_LINKS).then(|| {
            links.push(item);
            links.len() - 1
        })
    });
    match index {
        Some(i) => refresh(hwnd, Some(i)),
        None => {
            let text = if is_english() {
                format!("At most {MAX_LINKS} links.")
            } else {
                format!("最多只能放 {MAX_LINKS} 個連結。")
            };
            msg_box(hwnd, &text, MB_ICONWARNING);
        }
    }
}

unsafe fn edit(hwnd: HWND, i: usize) {
    let Some(it) = app(|a| a.cfg.links(a.editor_kind).get(i).cloned()) else {
        return;
    };
    let mut fields = vec![
        Field {
            label: t("名稱(&N)：", "&Name:"),
            value: &it.name,
            required: true,
            browse: false,
        },
        Field {
            label: t("路徑(&P)：", "&Path:"),
            value: &it.path,
            required: true,
            browse: true,
        },
    ];
    if kind() == Kind::Programs {
        fields.push(Field {
            label: t("參數(&A)：", "&Args:"),
            value: &it.args,
            required: false,
            browse: false,
        });
    }
    let Some(v) = prompt(hwnd, t("編輯連結", "Edit link"), &fields) else {
        return;
    };
    // 路徑照使用者輸入的原樣存（環境變數不展開）；路徑沒改就保留原本指定的圖示來源
    edit_links(|links| {
        let icon = if v[1] == it.path {
            it.icon.clone()
        } else {
            String::new()
        };
        links[i] = Item {
            name: v[0].clone(),
            path: v[1].clone(),
            args: v.get(2).cloned().unwrap_or_default(),
            icon,
        };
    });
    refresh(hwnd, Some(i));
}

unsafe fn command(hwnd: HWND, id: i32) {
    if id == ID_CANCEL {
        DestroyWindow(hwnd);
        return;
    }
    let sel = selection(hwnd);
    match (id, sel) {
        (ID_ADD, _) => add(hwnd, false),
        (ID_ADD_FOLDER, _) => add(hwnd, true),
        (ID_EDIT, Some(i)) => edit(hwnd, i),
        (ID_REMOVE, Some(i)) => {
            edit_links(|links| {
                if i < links.len() {
                    links.remove(i);
                }
            });
            refresh(hwnd, Some(i));
        }
        (ID_UP | ID_DOWN, Some(i)) => {
            let to = if id == ID_UP { i.checked_sub(1) } else { Some(i + 1) };
            let moved = edit_links(|links| {
                let to = to.filter(|&to| to < links.len())?;
                links.swap(i, to);
                Some(to)
            });
            if let Some(to) = moved {
                refresh(hwnd, Some(to));
            }
        }
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = dialog_msg(hwnd, msg, wp, lp) {
        return r;
    }
    match msg {
        WM_CREATE => {
            create_controls(hwnd);
            0
        }
        WM_SIZE => {
            layout(hwnd);
            0
        }
        WM_GETMINMAXINFO => {
            let dpi = app(|a| a.dpi);
            let mmi = &mut *(lp as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT {
                x: scale(480, dpi),
                y: scale(400, dpi),
            };
            0
        }
        WM_COMMAND => {
            command(hwnd, (wp & 0xFFFF) as i32);
            0
        }
        WM_NOTIFY => {
            let hdr = &*(lp as *const NmHdr);
            if hdr.id_from == ID_TREE as usize && !REFRESHING.with(|r| r.get()) {
                match hdr.code {
                    TVN_SELCHANGEDW => update_buttons(hwnd),
                    // 按兩下 = 編輯
                    NM_DBLCLK if selection(hwnd).is_some() => {
                        PostMessageW(hwnd, WM_COMMAND, ID_EDIT as usize, 0);
                    }
                    _ => {}
                }
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            // TreeView 不會自動釋放圖示清單
            let images = SendMessageW(GetDlgItem(hwnd, ID_TREE), TVM_SETIMAGELIST, 0, 0);
            if images != 0 {
                ImageList_Destroy(images as *mut c_void);
            }
            app(|a| {
                if a.editor == hwnd {
                    a.editor = null_mut();
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
