//! 類別編輯視窗：左邊 TreeView，右邊操作按鈕。
//! 程式：自訂類別 → 程式項目。文件：每個自訂類別對應一個資料夾（沒有子項目）。
//! 內建類別不會出現在這裡。所有變更立即存檔。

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
use crate::config::{Category, Item, Kind, MAX_CATEGORIES, MAX_ITEMS};
use crate::dpi::scale;
use crate::icon_cache;
use crate::localization::{is_english, t};
use crate::shell::*;

const CLASS: &str = "AwayMenuBarEditor";
const ID_CANCEL: i32 = 2;
const ID_TREE: i32 = 100;
const ID_ADD_CAT: i32 = 101;
const ID_ADD_ITEM: i32 = 102;

const ID_EDIT: i32 = 104;
const ID_REMOVE: i32 = 105;
const ID_UP: i32 = 106;
const ID_DOWN: i32 = 107;
const ID_MOVE: i32 = 108;
/// 右側按鈕由上到下的順序
const SIDE_BUTTONS: [i32; 7] = [
    ID_ADD_CAT,
    ID_ADD_ITEM,
    ID_EDIT,
    ID_MOVE,
    ID_REMOVE,
    ID_UP,
    ID_DOWN,
];

// TreeView（自行定義，避免依賴 crate 版本間的型別差異）
const TVM_DELETEITEM: u32 = 0x1101;
const TVM_EXPAND: u32 = 0x1102;
const TVM_SETIMAGELIST: u32 = 0x1109;
const TVM_GETNEXTITEM: u32 = 0x110A;
const TVM_SELECTITEM: u32 = 0x110B;
const TVM_SETITEMHEIGHT: u32 = 0x111B;
const TVM_INSERTITEMW: u32 = 0x1132;
const TVM_GETITEMW: u32 = 0x113E;
const TVM_SETITEMW: u32 = 0x113F;
const TVGN_ROOT: usize = 0;
const TVGN_NEXT: usize = 1;
const TVGN_CHILD: usize = 4;
const TVS_CHECKBOXES: u32 = 0x0100;
/// 勾選框的狀態圖示：0 = 不顯示、1 = 未勾、2 = 已勾（放在 state 的 bit 12～15）
const TVIS_STATEIMAGEMASK: u32 = 0xF000;
const CHECK_NONE: u32 = 0 << 12;
const CHECK_OFF: u32 = 1 << 12;
const CHECK_ON: u32 = 2 << 12;
const TVN_ITEMCHANGEDW: u32 = -419i32 as u32;
const NM_CLICK: u32 = -2i32 as u32;
const TVN_KEYDOWN: u32 = -412i32 as u32;
/// 勾選狀態可能在通知之後才改變：稍後再更新按鈕
const WM_UPDATE_BUTTONS: u32 = WM_APP + 20;
const TVGN_CARET: usize = 9;
const TVE_EXPAND: usize = 2;
const TVIF_TEXT: u32 = 0x01;
const TVIF_IMAGE: u32 = 0x02;
const TVIF_PARAM: u32 = 0x04;
const TVIF_STATE: u32 = 0x08;
const TVIF_SELECTEDIMAGE: u32 = 0x20;
const TVIS_EXPANDED: u32 = 0x20;
/// HASBUTTONS | LINESATROOT | SHOWSELALWAYS | FULLROWSELECT（不畫虛線連接線）
const TVS_STYLE: u32 = 0x0001 | 0x0004 | 0x0020 | 0x1000;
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

#[repr(C)]
struct NmTvItemChange {
    hdr: NmHdr,
    changed: u32,
    h_item: isize,
    state_new: u32,
    state_old: u32,
    lparam: isize,
}

/// 樹狀結構中的選取：(類別索引, 項目索引)
type Sel = (usize, Option<usize>);

thread_local! {
    /// 重建樹的期間忽略選取變更通知
    static REFRESHING: Cell<bool> = const { Cell::new(false) };
}

fn title(kind: Kind) -> String {
    let what = match kind {
        Kind::Programs => t("程式", "Programs"),
        Kind::Documents => t("文件", "Documents"),
    };
    format!("{}{}", t("編輯類別：", "Edit categories: "), what)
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
    if kind == Kind::Programs {
        // 程式項目前面有勾選框（複選後一次移動 / 移除）。
        // 依文件說明，這個樣式要在建立後、加入項目前用 SetWindowLong 設定。
        let style = GetWindowLongPtrW(tree, GWL_STYLE);
        SetWindowLongPtrW(tree, GWL_STYLE, style | TVS_CHECKBOXES as isize);
    }
    let labels = [
        (ID_ADD_CAT, t("＋ 新增類別", "＋ Add category")),
        (ID_ADD_ITEM, t("＋ 新增程式…", "＋ Add program…")),
        (ID_EDIT, t("編輯…", "Edit…")),
        (ID_MOVE, t("移動到…", "Move to…")),
        (ID_REMOVE, t("移除", "Remove")),
        (ID_UP, t("↑ 上移", "↑ Move up")),
        (ID_DOWN, t("↓ 下移", "↓ Move down")),
        (ID_CANCEL, t("關閉", "Close")),
    ];
    for (id, text) in labels {
        // 文件類別就是一個資料夾，沒有「新增項目」，也沒有項目可以移動
        if (id == ID_ADD_ITEM || id == ID_MOVE) && kind == Kind::Documents {
            continue;
        }
        ctl(hwnd, "BUTTON", text, WS_TABSTOP, 0, 0, 0, 0, 0, id, font);
    }
    layout(hwnd);
    apply_theme(hwnd);
    let count = app(|a| a.cfg.cats(a.editor_kind).len());
    refresh(hwnd, None, &vec![true; count]);
}

/// 依視窗大小排列控制項：TreeView 約佔 70%，視窗變大時主要加大 TreeView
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
    place(ID_CANCEL, cw - pad - s(96), bottom_y, s(96), button_h);
}

// ───────────────────────── TreeView ─────────────────────────

/// `check`：勾選框的狀態（CHECK_NONE = 類別列不顯示勾選框）
unsafe fn tree_insert(
    tree: HWND,
    parent: isize,
    text: &str,
    image: i32,
    lparam: isize,
    check: u32,
) -> isize {
    let mut text_w = w(text);
    let mut ins: TvInsert = zeroed();
    ins.parent = parent;
    ins.insert_after = TVI_LAST;
    ins.item.mask = TVIF_TEXT | TVIF_PARAM | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_STATE;
    ins.item.state = check;
    ins.item.state_mask = TVIS_STATEIMAGEMASK;
    ins.item.text = text_w.as_mut_ptr();
    ins.item.image = image;
    ins.item.selected_image = image;
    ins.item.lparam = lparam;
    SendMessageW(tree, TVM_INSERTITEMW, 0, &ins as *const TvInsert as isize)
}

fn encode(sel: Sel) -> isize {
    ((sel.0 << 16) | sel.1.unwrap_or(0xFFFF)) as isize
}

fn decode(v: isize) -> Sel {
    let v = v as usize;
    let item = v & 0xFFFF;
    (v >> 16, (item != 0xFFFF).then_some(item))
}

/// 依設定重建整棵樹；`expanded[i]` 決定第 i 個類別是否展開，`sel` 是重建後要選取的節點
unsafe fn refresh(hwnd: HWND, sel: Option<Sel>, expanded: &[bool]) {
    let tree = GetDlgItem(hwnd, ID_TREE);
    let (cats, dpi, kind): (Vec<Category>, i32, Kind) =
        app(|a| (a.cfg.cats(a.editor_kind).clone(), a.dpi, a.editor_kind));

    // 圖示清單：0 = 資料夾，其餘為各項目自己的圖示
    let size = scale(16, dpi);
    let images = ImageList_Create(size, size, ILC_MASK_COLOR32, 16, 16);
    let add_image = |path: &str| {
        let icon = icon_cache::get(path, false);
        if icon.is_null() {
            -1
        } else {
            ImageList_ReplaceIcon(images, -1, icon)
        }
    };
    let folder = add_image(&expand_env("%SystemRoot%"));

    REFRESHING.with(|r| r.set(true));
    SendMessageW(tree, WM_SETREDRAW, 0, 0);
    SendMessageW(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    let old_images = SendMessageW(tree, TVM_SETIMAGELIST, 0, images as isize);
    if old_images != 0 {
        ImageList_Destroy(old_images as *mut c_void);
    }
    let mut sel_handle = 0;
    for (ci, c) in cats.iter().enumerate() {
        let label = match kind {
            Kind::Programs => format!("{} ({})", c.label(), c.items.len()),
            Kind::Documents if c.folder.is_empty() => {
                format!(
                    "{}  —  {}",
                    c.label(),
                    t("（尚未設定資料夾）", "(no folder set)")
                )
            }
            Kind::Documents => format!("{}  —  {}", c.label(), c.folder),
        };
        let hc = tree_insert(tree, TVI_ROOT, &label, folder, encode((ci, None)), CHECK_NONE);
        let items: &[Item] = if kind == Kind::Programs {
            &c.items
        } else {
            &[]
        };
        for (ii, it) in items.iter().enumerate() {
            let image = add_image(&expand_env(it.icon_source()));
            let hi = tree_insert(
                tree,
                hc,
                &it.name,
                image,
                encode((ci, Some(ii))),
                CHECK_OFF,
            );
            if sel == Some((ci, Some(ii))) {
                sel_handle = hi;
            }
        }
        if expanded.get(ci).copied().unwrap_or(true) {
            SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, hc);
        }
        if sel == Some((ci, None)) {
            sel_handle = hc;
        }
    }
    SendMessageW(tree, WM_SETREDRAW, 1, 0);
    if sel_handle != 0 {
        SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, sel_handle);
    }
    REFRESHING.with(|r| r.set(false));
    InvalidateRect(tree, null(), 1);
    update_buttons(hwnd);
}

unsafe fn tree_item(tree: HWND, handle: isize) -> TvItem {
    let mut it: TvItem = zeroed();
    it.mask = TVIF_PARAM | TVIF_STATE;
    it.state_mask = TVIS_EXPANDED;
    it.h_item = handle;
    SendMessageW(tree, TVM_GETITEMW, 0, &mut it as *mut TvItem as isize);
    it
}

unsafe fn selection(hwnd: HWND) -> Option<Sel> {
    let tree = GetDlgItem(hwnd, ID_TREE);
    let h = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_CARET, 0);
    (h != 0).then(|| decode(tree_item(tree, h).lparam))
}

/// 目前每個類別是否展開（重建樹之前先記下來，重建後還原）
unsafe fn read_expanded(hwnd: HWND) -> Vec<bool> {
    let tree = GetDlgItem(hwnd, ID_TREE);
    let mut out = Vec::new();
    let mut h = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_ROOT, 0);
    while h != 0 {
        out.push(tree_item(tree, h).state & TVIS_EXPANDED != 0);
        h = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_NEXT, h);
    }
    out
}

/// 勾選框的狀態（CHECK_NONE / CHECK_OFF / CHECK_ON）
unsafe fn check_state(tree: HWND, handle: isize) -> u32 {
    let mut it: TvItem = zeroed();
    it.mask = TVIF_STATE;
    it.state_mask = TVIS_STATEIMAGEMASK;
    it.h_item = handle;
    SendMessageW(tree, TVM_GETITEMW, 0, &mut it as *mut TvItem as isize);
    it.state & TVIS_STATEIMAGEMASK
}

/// 所有打勾的程式項目：(類別索引, 項目索引)，依樹的順序
unsafe fn checked(hwnd: HWND) -> Vec<(usize, usize)> {
    let tree = GetDlgItem(hwnd, ID_TREE);
    let mut out = Vec::new();
    let mut hc = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_ROOT, 0);
    while hc != 0 {
        let mut hi = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_CHILD, hc);
        while hi != 0 {
            if check_state(tree, hi) == CHECK_ON {
                if let (ci, Some(ii)) = decode(tree_item(tree, hi).lparam) {
                    out.push((ci, ii));
                }
            }
            hi = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_NEXT, hi);
        }
        hc = SendMessageW(tree, TVM_GETNEXTITEM, TVGN_NEXT, hc);
    }
    out
}

/// 移動 / 移除的對象：有打勾的就是所有打勾的項目，否則是目前選取的那一個程式
unsafe fn targets(hwnd: HWND) -> Vec<(usize, usize)> {
    let marked = checked(hwnd);
    if !marked.is_empty() {
        return marked;
    }
    match selection(hwnd) {
        Some((ci, Some(ii))) => vec![(ci, ii)],
        _ => Vec::new(),
    }
}

/// 類別列不該有勾選框（按空白鍵可能讓它冒出來）：發現了就拿掉
unsafe fn on_item_changed(hwnd: HWND, change: &NmTvItemChange) {
    let tree = GetDlgItem(hwnd, ID_TREE);
    let is_category = decode(change.lparam).1.is_none();
    if is_category && change.state_new & TVIS_STATEIMAGEMASK != CHECK_NONE {
        let mut it: TvItem = zeroed();
        it.mask = TVIF_STATE;
        it.h_item = change.h_item;
        it.state = CHECK_NONE;
        it.state_mask = TVIS_STATEIMAGEMASK;
        SendMessageW(tree, TVM_SETITEMW, 0, &it as *const TvItem as isize);
    }
    update_buttons(hwnd);
}

/// 依選取狀態啟用 / 停用右側按鈕
unsafe fn update_buttons(hwnd: HWND) {
    let sel = selection(hwnd);
    let has_targets = !targets(hwnd).is_empty();
    let (cat_count, item_count) = app(|a| {
        let cats = a.cfg.cats(a.editor_kind);
        (
            cats.len(),
            sel.and_then(|(ci, _)| cats.get(ci))
                .map_or(0, |c| c.items.len()),
        )
    });
    let (can_up, can_down) = match sel {
        Some((ci, None)) => (ci > 0, ci + 1 < cat_count),
        Some((_, Some(ii))) => (ii > 0, ii + 1 < item_count),
        None => (false, false),
    };
    let states = [
        (ID_ADD_CAT, cat_count < MAX_CATEGORIES),
        (ID_ADD_ITEM, sel.is_some() && item_count < MAX_ITEMS),
        (ID_EDIT, sel.is_some()),
        (ID_MOVE, has_targets && cat_count > 1),
        (ID_REMOVE, sel.is_some() || has_targets),
        (ID_UP, can_up),
        (ID_DOWN, can_down),
    ];
    for (id, enabled) in states {
        let button = GetDlgItem(hwnd, id);
        if !button.is_null() {
            EnableWindow(button, enabled as i32);
        }
    }
}

// ───────────────────────── 操作 ─────────────────────────

/// 修改目前種類的類別清單並存檔
fn edit_cats<R>(f: impl FnOnce(&mut Vec<Category>) -> R) -> R {
    app(|a| {
        let kind = a.editor_kind;
        let r = f(a.cfg.cats_mut(kind));
        a.cfg.save();
        r
    })
}

fn file_stem(path: &str) -> String {
    let p = Path::new(path);
    p.file_stem()
        .or_else(|| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn name_field(value: &str) -> Field<'_> {
    Field {
        label: t("名稱(&N)：", "&Name:"),
        value,
        required: true,
        browse: false,
    }
}

/// 文件類別的欄位：名稱＋資料夾
fn folder_fields<'a>(name: &'a str, folder: &'a str) -> [Field<'a>; 2] {
    [
        name_field(name),
        Field {
            label: t("資料夾(&F)：", "&Folder:"),
            value: folder,
            required: true,
            browse: true,
        },
    ]
}

/// 把一個新程式加入選取的類別
unsafe fn add_item(hwnd: HWND, expanded: &mut [bool]) {
    let Some((ci, _)) = selection(hwnd) else {
        return;
    };
    let Some(path) = pick_program(hwnd) else {
        return;
    };
    let name = file_stem(&path);
    let ii = edit_cats(|cats| {
        cats[ci].items.push(Item::new(&name, path));
        cats[ci].items.len() - 1
    });
    expanded[ci] = true;
    refresh(hwnd, Some((ci, Some(ii))), expanded);
}

/// 把打勾（或選取）的程式移到另一個自訂類別：在「移動到…」按鈕下方列出類別讓使用者選
unsafe fn move_items(hwnd: HWND, targets: &[(usize, usize)], expanded: &mut [bool]) {
    if targets.is_empty() {
        return;
    }
    let names: Vec<String> = app(|a| {
        a.cfg
            .cats(a.editor_kind)
            .iter()
            .map(|c| c.label())
            .collect()
    });
    // 全部來自同一個類別時，清單裡不列那個類別
    let only_source = targets
        .iter()
        .all(|&(ci, _)| ci == targets[0].0)
        .then_some(targets[0].0);
    let menu = CreatePopupMenu();
    for (j, name) in names.iter().enumerate() {
        if only_source != Some(j) {
            AppendMenuW(menu, MF_STRING, j + 1, w(name).as_ptr());
        }
    }
    let mut rc: RECT = zeroed();
    GetWindowRect(GetDlgItem(hwnd, ID_MOVE), &mut rc);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN,
        rc.left,
        rc.bottom,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
    if cmd <= 0 {
        return;
    }
    let to = cmd as usize - 1;
    // 已經在目標類別裡的不用動；目標已有同一個程式的只從原類別移除；
    // 放不下全部就整批不動
    let moved = edit_cats(|cats| {
        if to >= cats.len() {
            return None;
        }
        let mut sources: Vec<(usize, usize)> = targets
            .iter()
            .copied()
            .filter(|&(ci, ii)| ci != to && ci < cats.len() && ii < cats[ci].items.len())
            .collect();
        if sources.is_empty() {
            return None;
        }
        let mut incoming: Vec<Item> = Vec::new();
        for &(ci, ii) in &sources {
            let item = &cats[ci].items[ii];
            let present = cats[to].items.iter().chain(&incoming).any(|i| i.same_target(item));
            if !present {
                incoming.push(item.clone());
            }
        }
        if cats[to].items.len() + incoming.len() > MAX_ITEMS {
            return Some(Err(()));
        }
        // 移過去之後要選取的：第一個搬動的程式在目標類別裡的位置
        let first = cats[sources[0].0].items[sources[0].1].clone();
        cats[to].items.extend(incoming);
        // 從後面往前刪，前面的索引才不會跑掉
        sources.sort_unstable_by(|a, b| b.cmp(a));
        for (ci, ii) in sources {
            cats[ci].items.remove(ii);
        }
        let pos = cats[to].items.iter().position(|i| i.same_target(&first));
        Some(Ok(pos))
    });
    match moved {
        Some(Ok(pos)) => {
            if let Some(e) = expanded.get_mut(to) {
                *e = true;
            }
            refresh(hwnd, Some((to, pos)), expanded);
        }
        Some(Err(())) => {
            let text = t("這個類別已經滿了。", "This category is full.");
            msg_box(hwnd, text, MB_ICONWARNING);
        }
        None => {}
    }
}

unsafe fn command(hwnd: HWND, id: i32) {
    if id == ID_CANCEL {
        DestroyWindow(hwnd);
        return;
    }
    let sel = selection(hwnd);
    let mut expanded = read_expanded(hwnd);
    let (count, docs) = app(|a| {
        (
            a.cfg.cats(a.editor_kind).len(),
            a.editor_kind == Kind::Documents,
        )
    });
    expanded.resize(count, true);
    match id {
        ID_ADD_CAT => {
            if expanded.len() >= MAX_CATEGORIES {
                return;
            }
            let title = t("新增類別", "Add category");
            let v = if docs {
                prompt(hwnd, title, &folder_fields("", ""))
            } else {
                prompt(hwnd, title, &[name_field("")])
            };
            let Some(v) = v else { return };
            let ci = edit_cats(|cats| {
                cats.push(Category {
                    name: v[0].clone(),
                    folder: v.get(1).cloned().unwrap_or_default(),
                    ..Default::default()
                });
                cats.len() - 1
            });
            expanded.push(true);
            refresh(hwnd, Some((ci, None)), &expanded);
        }
        ID_ADD_ITEM => add_item(hwnd, &mut expanded),
        ID_MOVE => move_items(hwnd, &targets(hwnd), &mut expanded),
        // 有打勾的程式：一次移除全部打勾的
        ID_REMOVE if !checked(hwnd).is_empty() => {
            let mut marked = checked(hwnd);
            let text = if is_english() {
                format!("Remove the {} checked item(s)?", marked.len())
            } else {
                format!("確定要移除勾選的 {} 個項目嗎？", marked.len())
            };
            if msg_box(hwnd, &text, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
                return;
            }
            let first = marked[0];
            marked.sort_unstable_by(|a, b| b.cmp(a));
            let len = edit_cats(|cats| {
                for &(ci, ii) in &marked {
                    if ii < cats[ci].items.len() {
                        cats[ci].items.remove(ii);
                    }
                }
                cats[first.0].items.len()
            });
            let ci = first.0;
            refresh(
                hwnd,
                Some((ci, (len > 0).then(|| first.1.min(len - 1)))),
                &expanded,
            );
        }
        ID_EDIT => match sel {
            Some((ci, None)) => {
                let (name, folder) = app(|a| {
                    let c = &a.cfg.cats(a.editor_kind)[ci];
                    (c.label(), c.folder.clone())
                });
                let title = t("編輯類別", "Edit category");
                let v = if docs {
                    // 文件類別：設定這個類別對應哪個資料夾
                    prompt(hwnd, title, &folder_fields(&name, &folder))
                } else {
                    prompt(hwnd, title, &[name_field(&name)])
                };
                let Some(v) = v else { return };
                edit_cats(|cats| {
                    cats[ci].name = v[0].clone();
                    if let Some(f) = v.get(1) {
                        cats[ci].folder = f.clone();
                        cats[ci].items.clear();
                    }
                });
                refresh(hwnd, sel, &expanded);
            }
            Some((ci, Some(ii))) => {
                let it = app(|a| a.cfg.cats(a.editor_kind)[ci].items[ii].clone());
                let fields = [
                    name_field(&it.name),
                    Field {
                        label: t("路徑(&P)：", "&Path:"),
                        value: &it.path,
                        required: true,
                        browse: true,
                    },
                    Field {
                        label: t("參數(&A)：", "&Args:"),
                        value: &it.args,
                        required: false,
                        browse: false,
                    },
                ];
                let Some(v) = prompt(hwnd, t("編輯項目", "Edit item"), &fields) else {
                    return;
                };
                // 路徑照使用者輸入的原樣存（環境變數不展開）
                edit_cats(|cats| {
                    // 路徑沒改就保留原本指定的圖示來源
                    let icon = if v[1] == it.path {
                        it.icon.clone()
                    } else {
                        String::new()
                    };
                    cats[ci].items[ii] = Item {
                        name: v[0].clone(),
                        path: v[1].clone(),
                        args: v[2].clone(),
                        icon,
                    }
                });
                refresh(hwnd, sel, &expanded);
            }
            None => {}
        },
        ID_REMOVE => match sel {
            Some((ci, None)) => {
                let (name, n) = app(|a| {
                    let c = &a.cfg.cats(a.editor_kind)[ci];
                    (c.label(), c.items.len())
                });
                let text = if docs {
                    if is_english() {
                        format!("Remove category \"{name}\"?\n(The folder itself is not deleted.)")
                    } else {
                        format!("確定要移除類別「{name}」嗎？\n（不會刪除資料夾本身。）")
                    }
                } else if is_english() {
                    format!("Remove category \"{name}\"?\nIts {n} item(s) will be removed too.")
                } else {
                    format!("確定要移除類別「{name}」嗎？\n裡面的 {n} 個項目也會一併移除。")
                };
                if msg_box(hwnd, &text, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
                    return;
                }
                let len = edit_cats(|cats| {
                    cats.remove(ci);
                    cats.len()
                });
                expanded.remove(ci);
                refresh(hwnd, (len > 0).then(|| (ci.min(len - 1), None)), &expanded);
            }
            Some((ci, Some(ii))) => {
                let len = edit_cats(|cats| {
                    cats[ci].items.remove(ii);
                    cats[ci].items.len()
                });
                refresh(
                    hwnd,
                    Some((ci, (len > 0).then(|| ii.min(len - 1)))),
                    &expanded,
                );
            }
            None => {}
        },
        ID_UP | ID_DOWN => {
            let up = id == ID_UP;
            let new_sel = edit_cats(|cats| match sel {
                Some((ci, None)) => {
                    let to = if up { ci.checked_sub(1)? } else { ci + 1 };
                    (to < cats.len()).then(|| {
                        cats.swap(ci, to);
                        expanded.swap(ci, to);
                        (to, None)
                    })
                }
                Some((ci, Some(ii))) => {
                    let to = if up { ii.checked_sub(1)? } else { ii + 1 };
                    (to < cats[ci].items.len()).then(|| {
                        cats[ci].items.swap(ii, to);
                        (ci, Some(to))
                    })
                }
                None => None,
            });
            if new_sel.is_some() {
                refresh(hwnd, new_sel, &expanded);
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
        WM_UPDATE_BUTTONS => {
            update_buttons(hwnd);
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
                    TVN_ITEMCHANGEDW => on_item_changed(hwnd, &*(lp as *const NmTvItemChange)),
                    // 勾選框是在這些通知之後才切換的：稍後再看一次
                    NM_CLICK | TVN_KEYDOWN => {
                        PostMessageW(hwnd, WM_UPDATE_BUTTONS, 0, 0);
                    }
                    // 在項目上按兩下 = 編輯（類別按兩下維持展開/收合）
                    // 文件類別沒有子項目，按兩下類別就是編輯
                    NM_DBLCLK => {
                        let docs = app(|a| a.editor_kind == Kind::Documents);
                        if matches!(selection(hwnd), Some((_, item)) if item.is_some() || docs) {
                            PostMessageW(hwnd, WM_COMMAND, ID_EDIT as usize, 0);
                        }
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
