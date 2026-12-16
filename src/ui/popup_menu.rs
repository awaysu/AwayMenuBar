//! 自繪下拉選單（程式 / 文件 / 設定共用）。
//!
//! 每一層選單是一個不搶焦點的 popup 視窗（圓角、外框與陰影由 DWM 提供）。
//! 選單開啟期間裝上低階滑鼠 / 鍵盤 hook：點到外面就關閉、方向鍵與 Enter / Esc 可操作，
//! 而目前使用中的應用程式不會失去鍵盤焦點。選單關閉時 hook 立即移除。

use std::cell::{Cell, RefCell};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::rc::Rc;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::menu_model::{Command, Context, MenuIcon, MenuItem, MenuItemKind};
use super::renderer::{draw_text, fill_rect, text_width, Buffer, Gfx};
use crate::app::{app, UI_TEXT_PX};
use crate::config::Item;
use crate::dpi::{scale, scale_pct};
use crate::icon_cache;
use crate::shell::*;
use crate::theme::Theme;

/// 送給工具列視窗：關閉所有選單
pub const WM_MENU_CLOSE: u32 = WM_APP + 1;
/// 送給工具列視窗：選單的鍵盤操作（wParam = 虛擬鍵碼）
pub const WM_MENU_KEY: u32 = WM_APP + 2;
/// 送給選單視窗：滑鼠滾輪（wParam = delta）
const WM_MENU_WHEEL: u32 = WM_APP + 3;
const WM_MOUSELEAVE: u32 = 0x02A3;

const CLASS: &str = "AwayMenuPopup";
const TIP_CLASS: &str = "AwayMenuTip";
const TIMER_SUBMENU: usize = 1;
const TIMER_SCROLL: usize = 2;
const TIMER_TIP: usize = 3;
/// 滑鼠停在類別上多久後展開子選單
const SUBMENU_DELAY_MS: u32 = 150;
/// 已有子選單開著時，換到別的項目要等久一點（讓滑鼠能斜向移進子選單而不被關掉）
const SUBMENU_SWITCH_DELAY_MS: u32 = 300;
const TIP_DELAY_MS: u32 = 600;

const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;
const GLYPH_CHECK: &str = "\u{E73E}";

/// 使用者在選單裡選了什麼
pub enum MenuAction {
    Launch(Item),
    Command(Command),
    AddToFrequent(Item),
    AddToPrograms(Item),
    /// 從程式選單的連結移除
    RemoveLink(Item),
    RemoveFrequent(Item),
}

/// 常用列上按住圖示：還沒拖動前記下起點，拖動後記下來源與目前的目標格
#[derive(Clone, Copy)]
enum DockDrag {
    Pressed { item: usize, x: i32 },
    Moving { from: usize, to: usize },
}

/// 一層選單
struct Level {
    hwnd: HWND,
    items: Rc<Vec<MenuItem>>,
    /// 每個項目的 UTF-16 文字（以 NUL 結尾）
    texts: Rc<Vec<Vec<u16>>>,
    /// 每個項目的 (y, 高度)，未扣除捲動量；常用列則是 (x, 寬度)
    rows: Rc<Vec<(i32, i32)>>,
    /// 「我的最愛」的橫向圖示列（1×10），不是直向選單
    dock: bool,
    /// 文字太長被省略的項目（滑鼠停留時顯示 Tooltip）
    truncated: Vec<bool>,
    hot: Option<usize>,
    /// 目前已展開子選單的項目
    child: Option<usize>,
    scroll: i32,
    content_h: i32,
    view_h: i32,
    /// 常用列的拖曳換位置
    drag: Option<DockDrag>,
}

impl Level {
    /// 常用列上可拖曳的程式格數（排在最前面，後面是空格與「搜尋程式」）
    fn dock_launch_count(&self) -> usize {
        self.items
            .iter()
            .take_while(|i| matches!(i.kind, MenuItemKind::Launch(_)))
            .count()
    }

    /// 拖曳中：第 j 格要畫第幾個項目
    fn display_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.items.len()).collect();
        if let Some(DockDrag::Moving { from, to }) = self.drag {
            let v = order.remove(from);
            order.insert(to, v);
        }
        order
    }

    fn max_scroll(&self) -> i32 {
        (self.content_h - self.view_h).max(0)
    }

    fn first_enabled(&self) -> Option<usize> {
        self.items.iter().position(|i| i.enabled())
    }
}

struct State {
    owner: HWND,
    /// 是哪一顆工具列按鈕開的
    button: i32,
    levels: Vec<Level>,
    mouse_hook: HHOOK,
    key_hook: HHOOK,
}

thread_local! {
    static MENU: RefCell<Option<State>> = const { RefCell::new(None) };
    static TIP: Cell<HWND> = const { Cell::new(null_mut()) };
    static TIP_TEXT: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

/// 短暫借用選單狀態。closure 內不可呼叫會重入視窗程序的 API。
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    MENU.with(|m| m.borrow_mut().as_mut().map(f))
}

fn with_level<R>(hwnd: HWND, f: impl FnOnce(usize, &mut Level) -> R) -> Option<R> {
    with(|s| {
        s.levels
            .iter_mut()
            .enumerate()
            .find(|(_, l)| l.hwnd == hwnd)
            .map(|(i, l)| f(i, l))
    })
    .flatten()
}

/// 目前開著的選單屬於哪一顆工具列按鈕
pub fn open_button() -> Option<i32> {
    MENU.with(|m| m.borrow().as_ref().map(|s| s.button))
}

// ───────────────────────── 尺寸 ─────────────────────────

struct Metrics {
    dpi: i32,
    font: HFONT,
    glyph_font: HFONT,
    theme: Theme,
    text_px: i32,
    icon_px: i32,
    large_icon: bool,
    row_h: i32,
    sep_h: i32,
    /// 選單左右 / 上下的內距
    pad_x: i32,
    pad_y: i32,
    /// 項目左側內距
    inner: i32,
    /// 圖示與文字的間距
    gap: i32,
    arrow_w: i32,
    /// 項目右側內距
    right: i32,
    /// 可捲動時，上下捲動區的高度
    zone: i32,
}

fn metrics() -> Metrics {
    let (dpi, font, glyph_font, theme, pct) = app(|a| {
        (
            a.dpi,
            a.fonts.menu,
            a.fonts.menu_glyph,
            a.theme,
            a.cfg.menu_scale,
        )
    });
    let s = |v| scale(v, dpi);
    let text_px = scale_pct(UI_TEXT_PX, pct, dpi);
    let icon_px = scale_pct(16, pct, dpi);
    Metrics {
        dpi,
        font,
        glyph_font,
        theme,
        text_px,
        icon_px,
        large_icon: pct > 110, // 放大時改用 32px 系列的圖示來縮，比放大 16px 清楚
        row_h: (text_px + s(14)).max(icon_px + s(10)),
        sep_h: s(7),
        pad_x: s(4),
        pad_y: s(5),
        inner: s(8),
        gap: s(10),
        arrow_w: s(12),
        right: s(10),
        zone: s(16),
    }
}

// ───────────────────────── 建立 / 關閉 ─────────────────────────

enum Place {
    /// 第一層：貼在工具列按鈕（螢幕座標）下方
    Below(RECT),
    /// 子選單：貼在上一層視窗旁邊，對齊某個項目的頂端
    /// `prefer_left`：上一層已經是向左展開的，這一層延續同方向，避免蓋住更上層
    Beside {
        parent: RECT,
        item_top: i32,
        prefer_left: bool,
    },
}

unsafe fn register() {
    for (name, proc) in [
        (CLASS, menu_proc as WndProcFn),
        (TIP_CLASS, tip_proc as WndProcFn),
    ] {
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = hinstance();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        let class = w(name);
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc); // 重複註冊會失敗，無妨
    }
}

type WndProcFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// 目前螢幕的可用區域（扣掉工作列）
unsafe fn work_area(pt: POINT) -> RECT {
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(mon, &mut mi);
    mi.rcWork
}

/// 常用列的尺寸（96 DPI）：每格 48、間距 2、外圍內距 6、圖示 32
const DOCK_CELL: i32 = 48;
const DOCK_GAP: i32 = 2;
const DOCK_PAD: i32 = 6;
const DOCK_ICON: i32 = 32;

/// 建立一層選單的視窗（尚未顯示）
unsafe fn build_level(owner: HWND, items: Rc<Vec<MenuItem>>, place: Place, dock: bool) -> Level {
    let m = metrics();
    let s = |v| scale(v, m.dpi);
    let texts: Vec<Vec<u16>> = items.iter().map(|i| w(&i.text)).collect();

    let (width, content_h, rows, truncated): (i32, i32, Vec<(i32, i32)>, Vec<bool>) = if dock {
        // 橫向排列的圖示格；有程式的格子滑鼠停留時用 Tooltip 顯示名稱
        let (cell, gap, pad) = (s(DOCK_CELL), s(DOCK_GAP), s(DOCK_PAD));
        let rows: Vec<(i32, i32)> = (0..items.len() as i32)
            .map(|i| (pad + i * (cell + gap), cell))
            .collect();
        let width = pad * 2 + items.len() as i32 * (cell + gap) - gap;
        let tips = items.iter().map(|i| i.enabled()).collect();
        (width, cell + pad * 2, rows, tips)
    } else {
        // 量文字寬度 → 選單寬度
        let max_text = s(360);
        let hdc = GetDC(null_mut());
        let widths: Vec<i32> = texts.iter().map(|t| text_width(hdc, m.font, t)).collect();
        ReleaseDC(null_mut(), hdc);
        let text_w = widths.iter().copied().max().unwrap_or(0).min(max_text);
        let truncated = widths.iter().map(|&tw| tw > max_text).collect();
        let width =
            (m.pad_x * 2 + m.inner + m.icon_px + m.gap + text_w + s(20) + m.arrow_w + m.right)
                .max(s(180));
        // 每個項目的位置
        let mut rows = Vec::with_capacity(items.len());
        let mut y = m.pad_y;
        for item in items.iter() {
            let h = if matches!(item.kind, MenuItemKind::Separator) {
                m.sep_h
            } else {
                m.row_h
            };
            rows.push((y, h));
            y += h;
        }
        (width, y + m.pad_y, rows, truncated)
    };

    // 位置：不超出目前螢幕的可用區域
    let anchor = match &place {
        Place::Below(r) => POINT {
            x: r.left,
            y: r.bottom,
        },
        Place::Beside {
            parent, item_top, ..
        } => POINT {
            x: parent.right,
            y: *item_top,
        },
    };
    let work = work_area(anchor);
    let margin = s(4);
    let mut view_h = content_h.min(work.bottom - work.top - margin * 2);
    let (x, y) = match place {
        Place::Below(r) => {
            let x = r
                .left
                .min(work.right - width - margin)
                .max(work.left + margin);
            // 預設向下展開；工具列被拖到螢幕下方（例如工作列附近）、下面放不下時改成向上
            let gap = s(2);
            let top_edge = r.top.min(work.bottom); // 工具列蓋在工作列上時，以可用區域底端為準
            let below = work.bottom - margin - (r.bottom + gap);
            let above = top_edge - gap - (work.top + margin);
            if below >= content_h || below >= above {
                view_h = view_h.min(below); // 不夠高就變成可捲動
                (x, r.bottom + gap)
            } else {
                view_h = view_h.min(above);
                (x, top_edge - gap - view_h)
            }
        }
        Place::Beside {
            parent,
            item_top,
            prefer_left,
        } => {
            let overlap = s(3);
            let (right_x, left_x) = (parent.right - overlap, parent.left - width + overlap);
            let fits_right = right_x + width <= work.right - margin;
            let fits_left = left_x >= work.left + margin;
            // 預設向右；右邊放不下（或上一層已向左且左邊放得下）就向左
            let x = if (prefer_left && fits_left) || !fits_right {
                left_x
            } else {
                right_x
            };
            let x = x.max(work.left + margin);
            let y = (item_top - m.pad_y)
                .min(work.bottom - margin - view_h)
                .max(work.top + margin);
            (x, y)
        }
    };

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        w(CLASS).as_ptr(),
        null(),
        WS_POPUP,
        x,
        y,
        width,
        view_h,
        owner,
        null_mut(),
        hinstance(),
        null(),
    );
    // Windows 11：由 DWM 畫圓角、1px 外框與陰影
    dwm_set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    dwm_set(hwnd, DWMWA_BORDER_COLOR, m.theme.border);

    Level {
        hwnd,
        items,
        texts: Rc::new(texts),
        rows: Rc::new(rows),
        dock,
        truncated,
        hot: None,
        child: None,
        scroll: 0,
        content_h,
        view_h,
        drag: None,
    }
}

/// 開啟選單。`anchor` 是工具列按鈕的螢幕座標；`dock` = 橫向的常用圖示列。
pub unsafe fn open(owner: HWND, button: i32, items: Vec<MenuItem>, anchor: RECT, dock: bool) {
    close_all();
    register();
    let level = build_level(owner, Rc::new(items), Place::Below(anchor), dock);
    let hwnd = level.hwnd;
    let state = State {
        owner,
        button,
        levels: vec![level],
        mouse_hook: SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), hinstance(), 0),
        key_hook: SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook_proc), hinstance(), 0),
    };
    MENU.with(|m| *m.borrow_mut() = Some(state));
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    InvalidateRect(owner, null(), 0); // 工具列按鈕變成「選單開啟」狀態
}

/// 關閉所有選單並移除 hook
pub unsafe fn close_all() {
    let Some(state) = MENU.with(|m| m.borrow_mut().take()) else {
        return;
    };
    UnhookWindowsHookEx(state.mouse_hook);
    UnhookWindowsHookEx(state.key_hook);
    hide_tip();
    for level in state.levels.iter().rev() {
        DestroyWindow(level.hwnd);
    }
    InvalidateRect(state.owner, null(), 0);
}

/// 關閉第 `depth` 層（含）以後的選單
unsafe fn close_from(depth: usize) {
    let closed = with(|s| {
        if depth == 0 || depth >= s.levels.len() {
            return (Vec::new(), null_mut());
        }
        let hwnds: Vec<HWND> = s.levels.drain(depth..).map(|l| l.hwnd).collect();
        s.levels[depth - 1].child = None;
        (hwnds, s.levels[depth - 1].hwnd)
    });
    let Some((hwnds, parent)) = closed else {
        return;
    };
    hide_tip();
    for h in hwnds.into_iter().rev() {
        DestroyWindow(h);
    }
    if !parent.is_null() {
        InvalidateRect(parent, null(), 0);
    }
}

/// 展開第 `idx` 層第 `item` 項的子選單
unsafe fn open_child(idx: usize, item: usize, select_first: bool) {
    let sub = with(|s| match &s.levels.get(idx)?.items.get(item)?.kind {
        MenuItemKind::Submenu(sub) => Some(sub.clone()),
        _ => None,
    })
    .flatten();
    if let Some(sub) = sub {
        open_beside(idx, item, sub, select_first);
    }
}

/// 滑鼠右鍵：程式項目旁開「加入我的最愛 / 程式選單」的小選單；
/// 我的最愛列上任何一格（含空格）都可以「新增 / 移除」
unsafe fn open_context(idx: usize, item: usize) {
    let menu = with(|s| {
        let level = s.levels.get(idx)?;
        let it = level.items.get(item)?;
        let launch = match &it.kind {
            MenuItemKind::Launch(launch) => Some(launch),
            _ => None,
        };
        if level.dock {
            return Some(super::menu_model::favorites_context_menu(launch));
        }
        match launch {
            Some(launch) if it.context != Context::None => {
                Some(super::menu_model::context_menu(launch, it.context))
            }
            _ => None,
        }
    })
    .flatten();
    if let Some(menu) = menu {
        open_beside(idx, item, Rc::new(menu), false);
    }
}

/// 在第 `idx` 層第 `item` 項旁邊開一層新選單
unsafe fn open_beside(idx: usize, item: usize, sub: Rc<Vec<MenuItem>>, select_first: bool) {
    close_from(idx + 1);
    let found = with(|s| {
        let level = s.levels.get(idx)?;
        Some((
            s.owner,
            level.hwnd,
            level.rows.get(item)?.0 - level.scroll,
            idx.checked_sub(1).map(|p| s.levels[p].hwnd),
            level.dock.then_some(*level.rows.get(item)?),
        ))
    })
    .flatten();
    let Some((owner, parent_hwnd, row_top, grandparent, dock_cell)) = found else {
        return;
    };
    let mut parent: RECT = zeroed();
    GetWindowRect(parent_hwnd, &mut parent);
    let prefer_left = grandparent.is_some_and(|g| {
        let mut gr: RECT = zeroed();
        GetWindowRect(g, &mut gr);
        parent.left < gr.left
    });
    let place = match dock_cell {
        // 常用列是橫的：小選單開在那一格的正下方（或上方）
        Some((x, cw)) => Place::Below(RECT {
            left: parent.left + x,
            top: parent.top,
            right: parent.left + x + cw,
            bottom: parent.bottom,
        }),
        None => Place::Beside {
            parent,
            item_top: parent.top + row_top,
            prefer_left,
        },
    };
    let mut level = build_level(owner, sub, place, false);
    if select_first {
        level.hot = level.first_enabled();
    }
    let hwnd = level.hwnd;
    with(|s| {
        s.levels[idx].child = Some(item);
        s.levels[idx].hot = Some(item);
        s.levels.push(level);
    });
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    InvalidateRect(parent_hwnd, null(), 0);
}

/// 點擊 / Enter：展開子選單，或關閉選單並執行
unsafe fn activate(idx: usize, item: usize) {
    enum What {
        Submenu,
        Action(MenuAction),
    }
    let what = with(|s| {
        let kind = &s.levels.get(idx)?.items.get(item)?.kind;
        match kind {
            MenuItemKind::Submenu(_) => Some((s.owner, What::Submenu)),
            MenuItemKind::Launch(it) => {
                Some((s.owner, What::Action(MenuAction::Launch(it.clone()))))
            }
            MenuItemKind::Command(c) => Some((s.owner, What::Action(MenuAction::Command(*c)))),
            MenuItemKind::AddToFrequent(it) => Some((
                s.owner,
                What::Action(MenuAction::AddToFrequent(it.clone())),
            )),
            MenuItemKind::AddToPrograms(it) => Some((
                s.owner,
                What::Action(MenuAction::AddToPrograms(it.clone())),
            )),
            MenuItemKind::RemoveLink(it) => Some((
                s.owner,
                What::Action(MenuAction::RemoveLink(it.clone())),
            )),
            MenuItemKind::RemoveFrequent(it) => Some((
                s.owner,
                What::Action(MenuAction::RemoveFrequent(it.clone())),
            )),
            _ => None,
        }
    })
    .flatten();
    match what {
        Some((_, What::Submenu)) => open_child(idx, item, false),
        Some((owner, What::Action(action))) => {
            close_all();
            super::toolbar::on_menu_action(owner, action);
        }
        None => {}
    }
}

// ───────────────────────── 鍵盤 ─────────────────────────

/// 由工具列視窗在收到 WM_MENU_KEY 時呼叫
pub unsafe fn on_key(vk: u32) {
    let Some(count) = with(|s| s.levels.len()) else {
        return;
    };
    let idx = count - 1; // 鍵盤永遠操作最深的那一層
                         // 常用列是橫的：左右鍵移動，上下鍵沒有作用
    let vk = match (with(|s| s.levels[idx].dock) == Some(true), vk) {
        (true, VK_RIGHT) => VK_DOWN,
        (true, VK_LEFT) => VK_UP,
        (true, VK_UP | VK_DOWN) => return,
        (_, vk) => vk,
    };
    match vk {
        VK_ESCAPE if count == 1 => close_all(),
        VK_ESCAPE | VK_LEFT => close_from(idx),
        VK_UP | VK_DOWN | VK_HOME | VK_END => {
            let m = metrics();
            let hwnd = with(|s| {
                let level = &mut s.levels[idx];
                let enabled: Vec<usize> = (0..level.items.len())
                    .filter(|&i| level.items[i].enabled())
                    .collect();
                if !enabled.is_empty() {
                    let n = enabled.len();
                    let pos = level.hot.and_then(|h| enabled.iter().position(|&i| i == h));
                    let next = match vk {
                        VK_DOWN => pos.map_or(0, |p| (p + 1) % n),
                        VK_UP => pos.map_or(n - 1, |p| (p + n - 1) % n),
                        VK_HOME => 0,
                        _ => n - 1,
                    };
                    level.hot = Some(enabled[next]);
                    ensure_visible(level, enabled[next], m.zone);
                }
                level.hwnd
            });
            if let Some(hwnd) = hwnd {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        VK_RIGHT | VK_RETURN => {
            let target = with(|s| {
                let level = &s.levels[idx];
                level
                    .hot
                    .map(|h| (h, matches!(level.items[h].kind, MenuItemKind::Submenu(_))))
            })
            .flatten();
            match target {
                Some((h, true)) => open_child(idx, h, true),
                Some((h, false)) if vk == VK_RETURN => activate(idx, h),
                _ => {}
            }
        }
        _ => {}
    }
}

fn ensure_visible(level: &mut Level, item: usize, zone: i32) {
    if level.max_scroll() == 0 {
        return;
    }
    let (y, h) = level.rows[item];
    if y - level.scroll < zone {
        level.scroll = y - zone;
    } else if y + h - level.scroll > level.view_h - zone {
        level.scroll = y + h - level.view_h + zone;
    }
    level.scroll = level.scroll.clamp(0, level.max_scroll());
}

// ───────────────────────── Hook ─────────────────────────

/// 點到的視窗是不是我們自己的（工具列或任一層選單）
fn is_ours(target: HWND) -> bool {
    MENU.with(|m| match m.try_borrow() {
        Ok(state) => state
            .as_ref()
            .is_some_and(|s| s.owner == target || s.levels.iter().any(|l| l.hwnd == target)),
        Err(_) => true,
    })
}

fn owner_window() -> HWND {
    MENU.with(|m| {
        m.try_borrow()
            .ok()
            .and_then(|s| s.as_ref().map(|s| s.owner))
            .unwrap_or(null_mut())
    })
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lp as *const MSLLHOOKSTRUCT);
        let target = WindowFromPoint(info.pt);
        match wp as u32 {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if !is_ours(target) => {
                // 點到選單外面：關閉選單，這次點擊照常交給被點到的視窗
                PostMessageW(owner_window(), WM_MENU_CLOSE, 0, 0);
            }
            WM_MOUSEWHEEL if is_ours(target) && target != owner_window() => {
                let delta = (info.mouseData >> 16) as i16 as isize;
                PostMessageW(target, WM_MENU_WHEEL, delta as usize, 0);
                return 1;
            }
            _ => {}
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

unsafe extern "system" fn key_hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let vk = (*(lp as *const KBDLLHOOKSTRUCT)).vkCode;
        let down = matches!(wp as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let navigation = matches!(
            vk,
            VK_RETURN | VK_ESCAPE | VK_END | VK_HOME | VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN
        );
        if navigation {
            // 選單開著時，這些按鍵由選單處理，不傳給目前的應用程式
            if down {
                PostMessageW(owner_window(), WM_MENU_KEY, vk as usize, 0);
            }
            return 1;
        }
        // Alt、Win、Tab：使用者要切換視窗，關掉選單
        if down && matches!(vk, 0x09 | 0x12 | 0x5B | 0x5C | 0xA4 | 0xA5) {
            PostMessageW(owner_window(), WM_MENU_CLOSE, 0, 0);
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}

// ───────────────────────── 繪製 ─────────────────────────

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let snapshot = with_level(hwnd, |_, l| {
        (
            l.items.clone(),
            l.texts.clone(),
            l.rows.clone(),
            l.hot,
            l.child,
            l.scroll,
            l.max_scroll(),
            l.dock,
            l.display_order(),
            match l.drag {
                Some(DockDrag::Moving { to, .. }) => Some(to),
                _ => None,
            },
        )
    });
    let Some((items, texts, rows, hot, child, scroll, max_scroll, dock, order, drop_slot)) =
        snapshot
    else {
        EndPaint(hwnd, &ps);
        return;
    };
    let m = metrics();
    let t = m.theme;
    let mut rc: RECT = zeroed();
    GetClientRect(hwnd, &mut rc);
    let (width, height) = (rc.right, rc.bottom);
    let buf = Buffer::new(hdc, width, height);
    fill_rect(buf.dc, &rc, t.menu_bg);

    if dock {
        // 常用列：一排圖示格。空格畫淡色外框，不能點。
        let s = |v| scale(v, m.dpi);
        let (top, cell_h) = (s(DOCK_PAD), height - s(DOCK_PAD) * 2);
        {
            let g = Gfx::new(buf.dc);
            for (slot, &i) in order.iter().enumerate() {
                let item = &items[i];
                let (x, cw) = rows[slot];
                // 拖曳中只標示放下的位置
                let highlighted = match drop_slot {
                    Some(d) => d == slot,
                    None => hot == Some(i) || child == Some(i),
                };
                if !item.enabled() {
                    let inset = s(7) as f32;
                    g.stroke_round(
                        x as f32 + inset,
                        top as f32 + inset,
                        cw as f32 - inset * 2.0,
                        cell_h as f32 - inset * 2.0,
                        s(6) as f32,
                        (m.dpi as f32 / 96.0).max(1.0),
                        t.separator,
                    );
                } else if highlighted {
                    g.fill_round(
                        x as f32,
                        top as f32,
                        cw as f32,
                        cell_h as f32,
                        s(6) as f32,
                        t.hover,
                    );
                }
            }
        }
        let icon_px = s(DOCK_ICON);
        for (slot, &i) in order.iter().enumerate() {
            let item = &items[i];
            if let MenuIcon::Glyph(glyph) = &item.icon {
                // 搜尋格：字型圖示置中
                let (x, cw) = rows[slot];
                let cell = RECT {
                    left: x,
                    top,
                    right: x + cw,
                    bottom: top + cell_h,
                };
                draw_text(buf.dc, m.glyph_font, t.text, &cell, &w(glyph), DT_CENTER);
            }
            if let MenuIcon::Shell(path) = &item.icon {
                let icon = icon_cache::get(path, true);
                if !icon.is_null() {
                    let (x, cw) = rows[slot];
                    let (ix, iy) = (x + (cw - icon_px) / 2, top + (cell_h - icon_px) / 2);
                    DrawIconEx(
                        buf.dc,
                        ix,
                        iy,
                        icon,
                        icon_px,
                        icon_px,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                }
            }
        }
        buf.finish();
        EndPaint(hwnd, &ps);
        return;
    }

    let visible = |i: usize| {
        let (y, h) = rows[i];
        let top = y - scroll;
        (top + h > 0 && top < height).then_some((top, h))
    };

    // 第一輪（GDI+）：選取底色與子選單箭頭
    {
        let g = Gfx::new(buf.dc);
        for (i, item) in items.iter().enumerate() {
            let Some((top, h)) = visible(i) else { continue };
            if item.enabled() && (hot == Some(i) || child == Some(i)) {
                let radius = scale(4, m.dpi) as f32;
                g.fill_round(
                    m.pad_x as f32,
                    top as f32,
                    (width - m.pad_x * 2) as f32,
                    h as f32,
                    radius,
                    t.hover,
                );
            }
            if matches!(item.kind, MenuItemKind::Submenu(_)) {
                let cx = (width - m.pad_x - m.right - m.arrow_w / 2) as f32;
                let stroke = (m.dpi as f32 / 96.0 * 1.2).max(1.0);
                g.chevron_right(
                    cx,
                    (top + h / 2) as f32,
                    m.text_px as f32 * 0.55,
                    stroke,
                    t.text_secondary,
                );
            }
        }
    }

    // 第二輪（GDI）：分隔線、圖示、文字
    for (i, item) in items.iter().enumerate() {
        let Some((top, h)) = visible(i) else { continue };
        if matches!(item.kind, MenuItemKind::Separator) {
            let y = top + h / 2;
            let line = RECT {
                left: m.pad_x + m.inner,
                top: y,
                right: width - m.pad_x - m.inner,
                bottom: y + 1,
            };
            fill_rect(buf.dc, &line, t.separator);
            continue;
        }
        let icon_x = m.pad_x + m.inner;
        let icon_rc = RECT {
            left: icon_x,
            top,
            right: icon_x + m.icon_px,
            bottom: top + h,
        };
        match &item.icon {
            MenuIcon::Shell(path) => {
                let icon = icon_cache::get(path, m.large_icon);
                if !icon.is_null() {
                    let y = top + (h - m.icon_px) / 2;
                    DrawIconEx(
                        buf.dc,
                        icon_x,
                        y,
                        icon,
                        m.icon_px,
                        m.icon_px,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                }
            }
            MenuIcon::Glyph(g) => {
                draw_text(buf.dc, m.glyph_font, t.text, &icon_rc, &w(g), DT_CENTER)
            }
            MenuIcon::DestructiveGlyph(g) => draw_text(
                buf.dc,
                m.glyph_font,
                t.destructive,
                &icon_rc,
                &w(g),
                DT_CENTER,
            ),
            MenuIcon::Check(true) => draw_text(
                buf.dc,
                m.glyph_font,
                t.text,
                &icon_rc,
                &w(GLYPH_CHECK),
                DT_CENTER,
            ),
            MenuIcon::Check(false) | MenuIcon::None => {}
        }
        let has_arrow = matches!(item.kind, MenuItemKind::Submenu(_));
        let text_rc = RECT {
            left: icon_x + m.icon_px + m.gap,
            top,
            right: width
                - m.pad_x
                - m.right
                - if has_arrow {
                    m.arrow_w + scale(8, m.dpi)
                } else {
                    0
                },
            bottom: top + h,
        };
        let color = if item.enabled() {
            t.text
        } else {
            t.text_disabled
        };
        draw_text(
            buf.dc,
            m.font,
            color,
            &text_rc,
            &texts[i],
            DT_LEFT | DT_END_ELLIPSIS,
        );
    }

    // 可捲動時，上下各蓋一條捲動提示
    if max_scroll > 0 {
        let g_zone = |up: bool| RECT {
            left: 0,
            top: if up { 0 } else { height - m.zone },
            right: width,
            bottom: if up { m.zone } else { height },
        };
        for up in [true, false] {
            let active = if up { scroll > 0 } else { scroll < max_scroll };
            if !active {
                continue;
            }
            let zone = g_zone(up);
            fill_rect(buf.dc, &zone, t.menu_bg);
            let g = Gfx::new(buf.dc);
            let size = scale(9, m.dpi) as f32;
            g.triangle(
                (width / 2) as f32,
                ((zone.top + zone.bottom) / 2) as f32,
                size,
                up,
                t.text_secondary,
            );
        }
    }

    buf.finish();
    EndPaint(hwnd, &ps);
}

// ───────────────────────── 滑鼠 ─────────────────────────

#[derive(PartialEq)]
enum Hit {
    None,
    Item(usize),
    ScrollUp,
    ScrollDown,
}

/// `y` 是主軸座標：直向選單用 y，常用列用 x（見 `main_axis`）
fn hit_test(level: &Level, y: i32, zone: i32) -> Hit {
    if level.max_scroll() > 0 {
        if y < zone && level.scroll > 0 {
            return Hit::ScrollUp;
        }
        if y >= level.view_h - zone && level.scroll < level.max_scroll() {
            return Hit::ScrollDown;
        }
    }
    let cy = y + level.scroll;
    match level
        .rows
        .iter()
        .position(|&(top, h)| cy >= top && cy < top + h)
    {
        Some(i) if level.items[i].enabled() => Hit::Item(i),
        _ => Hit::None,
    }
}

unsafe fn on_mouse_move(hwnd: HWND, y: i32) {
    let zone = metrics().zone;
    let result = with(|s| {
        let idx = s.levels.iter().position(|l| l.hwnd == hwnd)?;
        // 滑鼠進到子選單：上一層維持選取「開啟這個子選單的項目」，並取消它等待中的切換
        let parent = (idx > 0).then(|| {
            let p = &mut s.levels[idx - 1];
            let changed = p.hot != p.child;
            p.hot = p.child;
            (p.hwnd, changed)
        });
        let level = &mut s.levels[idx];
        let hit = hit_test(level, y, zone);
        let new_hot = if let Hit::Item(i) = hit {
            Some(i)
        } else {
            None
        };
        let changed = level.hot != new_hot;
        if changed {
            level.hot = new_hot;
        }
        let delay = if level.child.is_some() {
            SUBMENU_SWITCH_DELAY_MS
        } else {
            SUBMENU_DELAY_MS
        };
        let tip = new_hot.is_some_and(|i| level.truncated[i]);
        Some((
            parent,
            changed,
            delay,
            tip,
            matches!(hit, Hit::ScrollUp | Hit::ScrollDown),
        ))
    })
    .flatten();
    let Some((parent, changed, delay, tip, in_zone)) = result else {
        return;
    };

    if let Some((parent_hwnd, parent_changed)) = parent {
        KillTimer(parent_hwnd, TIMER_SUBMENU);
        if parent_changed {
            InvalidateRect(parent_hwnd, null(), 0);
        }
    }
    if changed {
        InvalidateRect(hwnd, null(), 0);
        SetTimer(hwnd, TIMER_SUBMENU, delay, None);
        hide_tip();
        if tip {
            SetTimer(hwnd, TIMER_TIP, TIP_DELAY_MS, None);
        } else {
            KillTimer(hwnd, TIMER_TIP);
        }
    }
    if in_zone {
        SetTimer(hwnd, TIMER_SCROLL, 30, None);
    }
    let mut tme = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    TrackMouseEvent(&mut tme);
}

unsafe fn on_timer(hwnd: HWND, id: usize) {
    match id {
        TIMER_SUBMENU => {
            KillTimer(hwnd, TIMER_SUBMENU);
            let info = with_level(hwnd, |idx, l| {
                let is_sub = l
                    .hot
                    .is_some_and(|h| matches!(l.items[h].kind, MenuItemKind::Submenu(_)));
                (idx, l.hot, l.child, is_sub)
            });
            match info {
                Some((idx, Some(h), child, true)) if child != Some(h) => open_child(idx, h, false),
                // 移到別的一般項目：收起已開的子選單（右鍵開的小選單在原項目上時保留）
                Some((idx, Some(h), Some(c), false)) if h != c => close_from(idx + 1),
                _ => {}
            }
        }
        TIMER_SCROLL => {
            // 滑鼠停在上下捲動區時持續捲動
            let m = metrics();
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let inside = pt.x >= 0 && pt.x < rc.right;
            let moved = with_level(hwnd, |_, l| {
                let step = match hit_test(l, pt.y, m.zone) {
                    Hit::ScrollUp if inside => -m.row_h / 3,
                    Hit::ScrollDown if inside => m.row_h / 3,
                    _ => return false,
                };
                l.scroll = (l.scroll + step).clamp(0, l.max_scroll());
                true
            });
            if moved == Some(true) {
                InvalidateRect(hwnd, null(), 0);
            } else {
                KillTimer(hwnd, TIMER_SCROLL);
            }
        }
        TIMER_TIP => {
            KillTimer(hwnd, TIMER_TIP);
            let text = with_level(hwnd, |_, l| {
                l.hot
                    .filter(|&h| l.truncated[h])
                    .map(|h| l.texts[h].clone())
            });
            if let Some(Some(text)) = text {
                show_tip(text);
            }
        }
        _ => {}
    }
}

// ───────────────────────── 常用列拖曳換位置 ─────────────────────────

/// 常用列按下左鍵：按在程式圖示上就開始追蹤（還不算拖曳，放開時仍是一般點擊）
unsafe fn dock_press(hwnd: HWND, x: i32) {
    let zone = metrics().zone;
    let pressed = with_level(hwnd, |_, l| {
        if !l.dock {
            return false;
        }
        match hit_test(l, x, zone) {
            Hit::Item(i) if i < l.dock_launch_count() => {
                l.drag = Some(DockDrag::Pressed { item: i, x });
                true
            }
            _ => false,
        }
    });
    if pressed == Some(true) {
        SetCapture(hwnd);
    }
}

/// 拖曳中的滑鼠移動。回傳 true = 已處理（不做一般的 hover）
unsafe fn dock_move(hwnd: HWND, x: i32) -> bool {
    let dpi = metrics().dpi;
    let stride = scale(DOCK_CELL, dpi) + scale(DOCK_GAP, dpi);
    let pad = scale(DOCK_PAD, dpi);
    let threshold = GetSystemMetrics(SM_CXDRAG).max(2);
    let result = with_level(hwnd, |idx, l| {
        let n = l.dock_launch_count();
        let slot = |x: i32| ((x - pad).div_euclid(stride)).clamp(0, n as i32 - 1) as usize;
        match l.drag {
            Some(DockDrag::Pressed { item, x: x0 }) if (x - x0).abs() >= threshold => {
                l.drag = Some(DockDrag::Moving {
                    from: item,
                    to: slot(x),
                });
                Some((idx, true, true))
            }
            Some(DockDrag::Moving { from, to }) => {
                let new_to = slot(x);
                l.drag = Some(DockDrag::Moving { from, to: new_to });
                Some((idx, new_to != to, false))
            }
            _ => None,
        }
    })
    .flatten();
    let Some((idx, changed, started)) = result else {
        return false;
    };
    if started {
        // 開始拖曳：收起右鍵小選單與 Tooltip
        KillTimer(hwnd, TIMER_SUBMENU);
        KillTimer(hwnd, TIMER_TIP);
        hide_tip();
        close_from(idx + 1);
    }
    if changed {
        InvalidateRect(hwnd, null(), 0);
    }
    true
}

/// 放開左鍵。回傳 true = 這是一次拖曳（已處理），false = 當成一般點擊
unsafe fn dock_release(hwnd: HWND) -> bool {
    // 先取出拖曳狀態再 ReleaseCapture（它會送 WM_CAPTURECHANGED）
    let drag = with_level(hwnd, |_, l| l.drag.take()).flatten();
    if drag.is_some() && GetCapture() == hwnd {
        ReleaseCapture();
    }
    let Some(DockDrag::Moving { from, to }) = drag else {
        return false;
    };
    if from != to {
        // 選單上的順序直接換好，不必重開
        let committed = with_level(hwnd, |_, l| {
            let items = Rc::get_mut(&mut l.items)?;
            let it = items.remove(from);
            items.insert(to, it);
            let texts = Rc::make_mut(&mut l.texts);
            let tx = texts.remove(from);
            texts.insert(to, tx);
            let tr = l.truncated.remove(from);
            l.truncated.insert(to, tr);
            l.hot = Some(to);
            let order: Vec<Item> = l
                .items
                .iter()
                .filter_map(|i| match &i.kind {
                    MenuItemKind::Launch(it) => Some(it.clone()),
                    _ => None,
                })
                .collect();
            Some(order)
        })
        .flatten();
        match committed {
            Some(order) => app(|a| a.cfg.reorder_frequent(order)),
            None => close_all(), // 不太可能：選單內容正被其他地方借用
        }
    }
    InvalidateRect(hwnd, null(), 0);
    true
}

/// 滑鼠訊息的主軸座標：直向選單取 y，橫向的常用列取 x
fn main_axis(hwnd: HWND, lp: LPARAM) -> i32 {
    let dock = with_level(hwnd, |_, l| l.dock) == Some(true);
    let shift = if dock { 0 } else { 16 };
    ((lp >> shift) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let pos = main_axis(hwnd, lp);
            if !dock_move(hwnd, pos) {
                on_mouse_move(hwnd, pos);
            }
            0
        }
        WM_LBUTTONDOWN => {
            dock_press(hwnd, main_axis(hwnd, lp));
            0
        }
        WM_CAPTURECHANGED => {
            // 拖曳被打斷（例如切換視窗）：取消，回到原本的順序
            if lp as HWND != hwnd && with_level(hwnd, |_, l| l.drag.take()).flatten().is_some() {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_RBUTTONUP => {
            let pos = main_axis(hwnd, lp);
            let zone = metrics().zone;
            // 我的最愛列：空格（不能點）也可以按右鍵新增
            let hit = with_level(hwnd, |idx, l| {
                let i = match hit_test(l, pos, zone) {
                    Hit::Item(i) => Some(i),
                    _ if l.dock => l
                        .rows
                        .iter()
                        .position(|&(x, w)| pos + l.scroll >= x && pos + l.scroll < x + w),
                    _ => None,
                };
                i.map(|i| (idx, i))
            })
            .flatten();
            if let Some((idx, i)) = hit {
                open_context(idx, i);
            }
            0
        }
        WM_MOUSELEAVE => {
            // 離開這一層：若有子選單開著，維持選取那個項目
            with_level(hwnd, |_, l| l.hot = l.child);
            KillTimer(hwnd, TIMER_TIP);
            hide_tip();
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            if dock_release(hwnd) {
                return 0;
            }
            let y = main_axis(hwnd, lp);
            let zone = metrics().zone;
            if let Some((idx, Hit::Item(i))) =
                with_level(hwnd, |idx, l| (idx, hit_test(l, y, zone)))
            {
                activate(idx, i);
            }
            0
        }
        WM_MENU_WHEEL => {
            let rows = (wp as isize as i32) / 120;
            let step = metrics().row_h * 3 * rows;
            with_level(hwnd, |_, l| {
                l.scroll = (l.scroll - step).clamp(0, l.max_scroll())
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_TIMER => {
            on_timer(hwnd, wp);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ───────────────────────── Tooltip（被省略的長檔名） ─────────────────────────

unsafe fn show_tip(text: Vec<u16>) {
    let (dpi, font) = app(|a| (a.dpi, a.fonts.ui));
    let mut tip = TIP.with(|t| t.get());
    if tip.is_null() {
        tip = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w(TIP_CLASS).as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance(),
            null(),
        );
        TIP.with(|t| t.set(tip));
    }
    let hdc = GetDC(null_mut());
    let tw = text_width(hdc, font, &text);
    ReleaseDC(null_mut(), hdc);
    TIP_TEXT.with(|t| *t.borrow_mut() = text);

    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let work = work_area(pt);
    let (width, height) = (tw + scale(16, dpi), scale(UI_TEXT_PX + 12, dpi));
    let x = (pt.x + scale(12, dpi))
        .min(work.right - width)
        .max(work.left);
    let y = (pt.y + scale(20, dpi)).min(work.bottom - height);
    SetWindowPos(
        tip,
        HWND_TOPMOST,
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    InvalidateRect(tip, null(), 0);
}

unsafe fn hide_tip() {
    let tip = TIP.with(|t| t.get());
    if !tip.is_null() {
        ShowWindow(tip, SW_HIDE);
    }
}

unsafe extern "system" fn tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let (dpi, font, theme) = app(|a| (a.dpi, a.fonts.ui, a.theme));
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            fill_rect(hdc, &rc, theme.menu_bg);
            let border = CreateSolidBrush(theme.border);
            FrameRect(hdc, &rc, border);
            DeleteObject(border);
            let text_rc = RECT {
                left: scale(8, dpi),
                top: 0,
                right: rc.right,
                bottom: rc.bottom,
            };
            TIP_TEXT.with(|t| draw_text(hdc, font, theme.text, &text_rc, &t.borrow(), DT_LEFT));
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
