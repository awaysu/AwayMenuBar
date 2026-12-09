//! 工具列視窗：四個扁平按鈕（九宮格設定 / 程式 / 文件 / 常用）。
//! 不搶鍵盤焦點（WS_EX_NOACTIVATE），圓角與外框由 DWM 提供，內容以 GDI / GDI+ 自繪。

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::menu_model::{category_menu, frequent_menu, settings_menu, Command};
use super::popup_menu::{self, MenuAction, WM_MENU_CLOSE, WM_MENU_KEY};
use super::renderer::{draw_text, fill_rect, text_width, Buffer, Gfx};
use super::{about_dialog, category_editor, search_dialog};
use crate::app::{app, rebuild_fonts, refresh_theme};
use crate::autostart;
use crate::config::{Item, Kind, MAX_ITEMS};
use crate::dpi::scale;
use crate::icon_cache;
use crate::localization::{set_english, t};
use crate::shell::*;
use crate::theme::Theme;

const CLASS: &str = "AwayMenuBarWindow";
const WM_MOUSELEAVE: u32 = 0x02A3;
/// 前景視窗改變（由 WinEvent hook 轉送）
const WM_FOREGROUND_CHANGED: u32 = WM_APP + 10;
const TIMER_TOPMOST: usize = 1;
/// 在工作列上時，前景視窗改變後的短時間密集檢查（工作列被啟用後會在幾百毫秒內把自己拉到最上層）
const TIMER_RAISE: usize = 2;
const RAISE_INTERVAL_MS: u32 = 30;
const RAISE_TICKS: u32 = 25;
/// 放在工作列上時的高度（96 DPI）＝ Windows 11 工作列的高度
const TASKBAR_HEIGHT: i32 = 48;

const BTN_SETTINGS: i32 = 0;
const BTN_PROGRAMS: i32 = 1;
const BTN_DOCUMENTS: i32 = 2;
const BTN_FREQUENT: i32 = 3;
const BUTTONS: usize = 4;

/// 四個按鈕在 96 DPI 下的寬度：設定 40、程式 100、文件 100、常用 100
const BUTTON_W: [i32; BUTTONS] = [40, 100, 100, 100];
const DEFAULT_WIDTH: i32 = 340;
const ICON: i32 = 16;
const ICON_TEXT_GAP: i32 = 6;
const BUTTON_PAD: i32 = 8;
const GRIP_W: i32 = 12;
const RESIZE_EDGE: i32 = 5;

#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: *mut c_void,
        callback: unsafe extern "system" fn(*mut c_void, u32, HWND, i32, i32, u32, u32),
        process: u32,
        thread: u32,
        flags: u32,
    ) -> *mut c_void;
}
const EVENT_SYSTEM_FOREGROUND: u32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum DragKind {
    /// 九宮格按鈕：只做水平移動；沒移動就當成點擊
    MoveHorizontal,
    /// 解鎖後的拖曳把手：一樣只能左右移動（上下位置由「位置」設定決定）
    MoveGrip,
    ResizeLeft,
    ResizeRight,
}

#[derive(Clone, Copy)]
struct Drag {
    kind: DragKind,
    cursor: POINT,
    window: RECT,
    moved: bool,
}

#[derive(Default)]
pub struct ToolbarState {
    /// 各按鈕標籤的文字寬度（像素）；九宮格沒有文字
    text_w: [i32; BUTTONS],
    hover: Option<i32>,
    pressed: Option<i32>,
    tracking: bool,
    drag: Option<Drag>,
    /// TIMER_RAISE 還要再檢查幾次
    raise_ticks: u32,
}

fn button_label(i: usize) -> &'static str {
    match i as i32 {
        BTN_FREQUENT => t("常用", "Frequent"),
        BTN_PROGRAMS => t("程式", "Programs"),
        BTN_DOCUMENTS => t("文件", "Documents"),
        _ => "",
    }
}

/// 字型或語言改變後重新量標籤寬度
pub unsafe fn measure_labels() {
    let font = app(|a| a.fonts.ui);
    let hdc = GetDC(null_mut());
    let widths = std::array::from_fn(|i| text_width(hdc, font, &w(button_label(i))));
    ReleaseDC(null_mut(), hdc);
    app(|a| a.toolbar.text_w = widths);
}

// ───────────────────────── 版面 ─────────────────────────

/// 繪圖與點擊測試需要的狀態快照
#[derive(Clone, Copy)]
struct View {
    theme: Theme,
    font: HFONT,
    text_w: [i32; BUTTONS],
    hover: Option<i32>,
    pressed: Option<i32>,
    locked: bool,
    dpi: i32,
}

#[derive(Clone, Copy, PartialEq)]
enum Zone {
    ResizeLeft,
    ResizeRight,
    Grip,
    Button(i32),
}

fn view() -> View {
    app(|a| View {
        theme: a.theme,
        font: a.fonts.ui,
        text_w: a.toolbar.text_w,
        hover: a.toolbar.hover,
        pressed: a.toolbar.pressed,
        locked: a.cfg.locked,
        dpi: a.dpi,
    })
}

impl View {
    fn s(&self, v: i32) -> i32 {
        scale(v, self.dpi)
    }

    /// 解鎖時左側拖曳把手的寬度
    fn grip(&self) -> i32 {
        if self.locked {
            0
        } else {
            self.s(GRIP_W)
        }
    }

    fn min_width(&self) -> i32 {
        self.grip() + self.s(136)
    }

    /// 四個按鈕的矩形：寬度永遠維持 40 : 100 : 100 : 100
    fn layout(&self, width: i32, height: i32) -> [RECT; BUTTONS] {
        let x0 = self.grip();
        let avail = (width - x0).max(0);
        let mut edges = [x0; BUTTONS + 1];
        let mut sum = 0;
        for i in 0..BUTTONS {
            sum += BUTTON_W[i];
            edges[i + 1] = x0 + avail * sum / DEFAULT_WIDTH;
        }
        std::array::from_fn(|i| RECT {
            left: edges[i],
            top: 0,
            right: edges[i + 1],
            bottom: height,
        })
    }

    fn zone(&self, hwnd: HWND, x: i32) -> Zone {
        let rc = client_rect(hwnd);
        if !self.locked {
            if x < self.s(RESIZE_EDGE) {
                return Zone::ResizeLeft;
            }
            if x >= rc.right - self.s(RESIZE_EDGE) {
                return Zone::ResizeRight;
            }
            if x < self.grip() {
                return Zone::Grip;
            }
        }
        let rects = self.layout(rc.right, rc.bottom);
        Zone::Button(
            rects
                .iter()
                .position(|r| x < r.right)
                .unwrap_or(BUTTONS - 1) as i32,
        )
    }
}

fn client_rect(hwnd: HWND) -> RECT {
    unsafe {
        let mut rc: RECT = zeroed();
        GetClientRect(hwnd, &mut rc);
        rc
    }
}

fn window_rect(hwnd: HWND) -> RECT {
    unsafe {
        let mut rc: RECT = zeroed();
        GetWindowRect(hwnd, &mut rc);
        rc
    }
}

/// 工具列高度：使用者指定的值，或自動 = 系統標準標題列高度（SM_CYCAPTION，已是實際像素）
fn bar_height(dpi: i32) -> i32 {
    let (custom, on_taskbar) = app(|a| (a.cfg.bar_height, a.cfg.on_taskbar()));
    if on_taskbar {
        scale(TASKBAR_HEIGHT, dpi) // 工作列上固定 48px
    } else if custom > 0 {
        scale(custom, dpi)
    } else {
        unsafe { GetSystemMetricsForDpi(SM_CYCAPTION, dpi as u32) }
    }
}

/// 預設位置：主螢幕頂端，停在最大化視窗的控制按鈕（最小化/最大化/關閉）左邊
fn default_pos(width: i32, dpi: i32) -> (i32, i32) {
    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    // Windows 11 的標題列按鈕每顆寬約 46（96 DPI）
    let caption_buttons = scale(46 * 3, dpi);
    (
        (screen_w - caption_buttons - scale(12, dpi) - width).max(0),
        0,
    )
}

/// 依「位置」設定把工具列貼到螢幕頂端（標題列）或工作列上；左右位置與寬度不變
unsafe fn place(hwnd: HWND) {
    let (dpi, on_taskbar) = app(|a| (a.dpi, a.cfg.on_taskbar()));
    let wr = window_rect(hwnd);
    let (width, height) = (wr.right - wr.left, bar_height(dpi));
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(MonitorFromRect(&wr, MONITOR_DEFAULTTONEAREST), &mut mi);
    let (screen, work) = (mi.rcMonitor, mi.rcWork);
    // 工作列的位置用「螢幕 − 工作區域」推算，不讀工作列視窗當下的座標：
    // Explorer 重新啟動的滑入動畫、隱藏中的工作列，視窗座標都可能在螢幕外，照抄會讓工具列跟著消失
    let y = if !on_taskbar {
        screen.top
    } else if work.bottom < screen.bottom {
        work.bottom + (screen.bottom - work.bottom - height) / 2 // 工作列在下方（一般情況）
    } else if work.top > screen.top {
        screen.top + (work.top - screen.top - height) / 2 // 工作列在上方
    } else {
        screen.bottom - height // 自動隱藏：貼齊螢幕底端
    };
    let y = y.min(screen.bottom - height).max(screen.top);
    let (left, right) = (screen.left, screen.right);
    let x = wr.left.min(right - width).max(left);
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
    // 在工作列上時，工作列被點擊後會蓋過來：改用較密的檢查把自己拉回最上層
    SetTimer(
        hwnd,
        TIMER_TOPMOST,
        if on_taskbar { 250 } else { 5000 },
        None,
    );
    InvalidateRect(hwnd, null(), 0);
}

/// 工作列是否蓋在工具列上面（Z 順序在我們之前，而且位置重疊）
unsafe fn covered_by_taskbar(hwnd: HWND) -> bool {
    let me = window_rect(hwnd);
    let mut above = GetWindow(hwnd, GW_HWNDPREV);
    while !above.is_null() {
        if IsWindowVisible(above) != 0 {
            let mut name = [0u16; 40];
            GetClassNameW(above, name.as_mut_ptr(), name.len() as i32);
            let class = from_w(&name);
            if class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd" {
                let r = window_rect(above);
                if r.left < me.right && me.left < r.right && r.top < me.bottom && me.top < r.bottom
                {
                    return true;
                }
            }
        }
        above = GetWindow(above, GW_HWNDPREV);
    }
    false
}

/// 圓角與外框顏色交給 DWM（Windows 11）
unsafe fn apply_frame(hwnd: HWND) {
    let (theme, locked) = app(|a| (a.theme, a.cfg.locked));
    dwm_set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL);
    dwm_set(
        hwnd,
        DWMWA_BORDER_COLOR,
        if locked {
            theme.border
        } else {
            theme.unlocked_border
        },
    );
}

// ───────────────────────── 繪製 ─────────────────────────

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let rc = client_rect(hwnd);
    let v = view();
    let t = v.theme;
    let open = popup_menu::open_button();
    let buf = Buffer::new(hdc, rc.right, rc.bottom);
    fill_rect(buf.dc, &rc, t.toolbar_bg);

    let rects = v.layout(rc.right, rc.bottom);
    let icon = v.s(ICON);
    let gap = v.s(ICON_TEXT_GAP);
    // 每個按鈕：圖示與文字當成一組置中；放不下完整文字就只留圖示
    let content: [(i32, bool); BUTTONS] = std::array::from_fn(|i| {
        let bw = rects[i].right - rects[i].left;
        let full = icon + gap + v.text_w[i];
        let show_text = i > 0 && full + v.s(BUTTON_PAD) * 2 <= bw;
        (
            rects[i].left + (bw - if show_text { full } else { icon }) / 2,
            show_text,
        )
    });

    {
        let g = Gfx::new(buf.dc);
        for (i, r) in rects.iter().enumerate() {
            let i32_i = i as i32;
            // 狀態底色：選單開啟 > 按下 > 滑鼠移入
            let bg = if open == Some(i32_i) {
                Some(t.selected)
            } else if v.pressed == Some(i32_i) {
                Some(t.pressed)
            } else if v.hover == Some(i32_i) {
                Some(t.hover)
            } else {
                None
            };
            if let Some(color) = bg {
                let inset = v.s(2) as f32;
                g.fill_round(
                    r.left as f32 + inset,
                    r.top as f32 + inset,
                    (r.right - r.left) as f32 - inset * 2.0,
                    (r.bottom - r.top) as f32 - inset * 2.0,
                    v.s(3) as f32,
                    color,
                );
            }
            let (x, y) = (content[i].0 as f32, ((rc.bottom - icon) / 2) as f32);
            match i32_i {
                BTN_FREQUENT => g.icon_star(x, y, icon as f32),
                BTN_PROGRAMS => g.icon_programs(x, y, icon as f32),
                BTN_DOCUMENTS => g.icon_documents(x, y, icon as f32),
                _ => g.icon_dots(x, y, icon as f32, t.accent), // 與「關於」視窗的圖示同色
            }
        }
        if !v.locked {
            // 解鎖：左側 2×4 點狀把手，外框加粗成 2px 強調色（DWM 外框 1px + 內側 1px）
            let unit = v.dpi as f32 / 96.0;
            g.grip(
                0.0,
                0.0,
                v.grip() as f32,
                rc.bottom as f32,
                unit,
                t.text_secondary,
            );
            g.stroke_round(
                0.0,
                0.0,
                rc.right as f32,
                rc.bottom as f32,
                v.s(4) as f32,
                unit,
                t.unlocked_border,
            );
        }
    }

    // 按鈕之間的淡色垂直分隔線（上下各留 5px）
    for r in &rects[1..] {
        let line = RECT {
            left: r.left,
            top: v.s(5),
            right: r.left + 1,
            bottom: rc.bottom - v.s(5),
        };
        fill_rect(buf.dc, &line, t.separator);
    }
    for i in 1..BUTTONS {
        if content[i].1 {
            let text_rc = RECT {
                left: content[i].0 + icon + gap,
                top: 0,
                right: rects[i].right,
                bottom: rc.bottom,
            };
            draw_text(
                buf.dc,
                v.font,
                t.text,
                &text_rc,
                &w(button_label(i)),
                DT_LEFT,
            );
        }
    }
    buf.finish();
    EndPaint(hwnd, &ps);
}

// ───────────────────────── 選單 ─────────────────────────

unsafe fn open_menu(hwnd: HWND, button: i32) {
    let items = match button {
        BTN_FREQUENT => frequent_menu(),
        BTN_PROGRAMS => category_menu(Kind::Programs),
        BTN_DOCUMENTS => category_menu(Kind::Documents),
        _ => settings_menu(),
    };
    let rc = client_rect(hwnd);
    let r = view().layout(rc.right, rc.bottom)[button as usize];
    let origin = window_rect(hwnd);
    let anchor = RECT {
        left: origin.left + r.left,
        top: origin.top,
        right: origin.left + r.right,
        bottom: origin.bottom,
    };
    popup_menu::open(hwnd, button, items, anchor, button == BTN_FREQUENT);
}

/// 再點一次已開啟選單的按鈕 = 只關閉；點另一顆 = 切換
unsafe fn toggle_menu(hwnd: HWND, button: i32) {
    if popup_menu::open_button() == Some(button) {
        popup_menu::close_all();
    } else {
        open_menu(hwnd, button);
    }
}

/// 選單項目被選取後由 popup_menu 呼叫（此時選單已關閉）
/// 把程式加入「常用」（None）或第 n 個程式自訂類別。`owner` 是出錯時訊息框的父視窗。
pub unsafe fn add_item_to(owner: HWND, target: Option<usize>, item: Item) {
    let Some(ci) = target else {
        return app(|a| a.cfg.add_frequent(item));
    };
    let added = app(|a| match a.cfg.programs.get_mut(ci) {
        Some(c) if c.items.len() < MAX_ITEMS => {
            if !c.items.iter().any(|i| i.same_target(&item)) {
                c.items.push(item);
                a.cfg.save();
            }
            true
        }
        _ => false,
    });
    if !added {
        let text = t("這個類別已經滿了。", "This category is full.");
        msg_box(owner, text, MB_ICONWARNING);
    }
    // 類別編輯視窗若開著，內容已過時：關掉，下次開啟時重新讀取
    let editor = app(|a| a.editor);
    if added && !editor.is_null() {
        DestroyWindow(editor);
    }
}

/// 把程式從第 `from` 個程式自訂類別移到第 `to` 個
pub unsafe fn move_item(owner: HWND, from: usize, to: usize, item: Item) {
    let moved = app(|a| {
        let progs = &mut a.cfg.programs;
        if from == to || from >= progs.len() || to >= progs.len() {
            return false;
        }
        let exists = progs[to].items.iter().any(|i| i.same_target(&item));
        if !exists && progs[to].items.len() >= MAX_ITEMS {
            return false;
        }
        if !exists {
            progs[to].items.push(item.clone());
        }
        // 只移走一筆（同一類別裡若有重複的，保留其他的）
        if let Some(pos) = progs[from].items.iter().position(|i| i.same_target(&item)) {
            progs[from].items.remove(pos);
        }
        a.cfg.save();
        true
    });
    if !moved {
        let text = t("這個類別已經滿了。", "This category is full.");
        msg_box(owner, text, MB_ICONWARNING);
        return;
    }
    let editor = app(|a| a.editor);
    if !editor.is_null() {
        DestroyWindow(editor);
    }
}

/// `button`：這個選單是哪一顆按鈕開的
pub unsafe fn on_menu_action(hwnd: HWND, button: i32, action: MenuAction) {
    let cmd = match action {
        MenuAction::Launch(item) => {
            // 從「程式」或「常用」啟動的才計入常用統計
            if button == BTN_PROGRAMS || button == BTN_FREQUENT {
                app(|a| a.cfg.record_usage(&item));
            }
            return launch(hwnd, &item);
        }
        MenuAction::AddTo(target, item) => return add_item_to(hwnd, target, item),
        MenuAction::MoveTo(from, to, item) => return move_item(hwnd, from, to, item),
        MenuAction::RemoveFrequent(item) => {
            app(|a| a.cfg.remove_frequent(&item));
            return open_menu(hwnd, BTN_FREQUENT); // 重新顯示更新後的常用列
        }
        MenuAction::Command(cmd) => cmd,
    };
    match cmd {
        Command::ToggleLock => {
            app(|a| {
                a.cfg.locked = !a.cfg.locked;
                a.cfg.save();
            });
            apply_frame(hwnd);
            // 解鎖後多了拖曳把手，寬度不足時自動加寬
            let (min, wr) = (view().min_width(), window_rect(hwnd));
            if wr.right - wr.left < min {
                resize(hwnd, min, wr.bottom - wr.top);
            }
            InvalidateRect(hwnd, null(), 0);
        }
        Command::EditPrograms => category_editor::open(hwnd, Kind::Programs),
        Command::EditDocuments => category_editor::open(hwnd, Kind::Documents),
        Command::About => about_dialog::open(hwnd),
        Command::Search => search_dialog::open(hwnd),
        Command::ToggleAutostart => {
            if !autostart::set(!autostart::enabled()) {
                let text = t(
                    "無法變更開機自動啟動設定。",
                    "Could not change the startup setting.",
                );
                msg_box(hwnd, text, MB_ICONERROR);
            }
        }
        Command::Exit => {
            DestroyWindow(hwnd);
        }
        Command::Language(english) => {
            app(|a| {
                a.cfg.lang = if english { "en" } else { "zh" }.into();
                a.cfg.save();
            });
            set_english(english);
            // 對話框的文字是建立時決定的：關掉，下次以新語言開啟
            for dialog in app(|a| [a.editor, a.about, a.search]) {
                if !dialog.is_null() {
                    DestroyWindow(dialog);
                }
            }
            rebuild_fonts(app(|a| a.dpi));
            InvalidateRect(hwnd, null(), 0);
        }
        Command::MenuScale(pct) => {
            app(|a| {
                a.cfg.menu_scale = pct;
                a.cfg.save();
            });
            rebuild_fonts(app(|a| a.dpi));
        }
        Command::BarHeight(h) => {
            app(|a| {
                a.cfg.bar_height = h;
                a.cfg.save();
            });
            place(hwnd);
        }
        Command::Dock(taskbar) => {
            app(|a| {
                a.cfg.dock = if taskbar { "taskbar" } else { "title" }.into();
                a.cfg.save();
            });
            place(hwnd);
            save_placement(hwnd);
        }
    }
}

unsafe fn resize(hwnd: HWND, width: i32, height: i32) {
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        width,
        height,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    InvalidateRect(hwnd, null(), 0);
}

// ───────────────────────── 拖曳 / 調整寬度 ─────────────────────────

unsafe fn begin_drag(hwnd: HWND, kind: DragKind) {
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    let window = window_rect(hwnd);
    app(|a| {
        a.toolbar.drag = Some(Drag {
            kind,
            cursor,
            window,
            moved: false,
        })
    });
    SetCapture(hwnd);
}

unsafe fn drag_move(hwnd: HWND) {
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    // 超過系統的拖曳門檻才算拖曳，否則放開時當成點擊
    let threshold = GetSystemMetrics(SM_CXDRAG).max(4);
    let min_width = view().min_width();
    let step = app(|a| {
        let d = a.toolbar.drag.as_mut()?;
        let (dx, dy) = (pt.x - d.cursor.x, pt.y - d.cursor.y);
        let started = !d.moved && (dx.abs() >= threshold || dy.abs() >= threshold);
        d.moved |= started;
        d.moved.then_some((*d, dx, started))
    });
    let Some((d, dx, started)) = step else {
        return;
    };
    if started {
        popup_menu::close_all();
    }
    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let vr = vx + GetSystemMetrics(SM_CXVIRTUALSCREEN);
    let (width, height) = (
        d.window.right - d.window.left,
        d.window.bottom - d.window.top,
    );
    let (mut x, y, mut cx) = (d.window.left, d.window.top, width);
    match d.kind {
        DragKind::MoveHorizontal | DragKind::MoveGrip => x = (x + dx).min(vr - width).max(vx),
        DragKind::ResizeLeft => {
            x = (x + dx).min(d.window.right - min_width).max(vx);
            cx = d.window.right - x;
        }
        DragKind::ResizeRight => cx = (width + dx).max(min_width).min(vr - x),
    }
    SetWindowPos(
        hwnd,
        null_mut(),
        x,
        y,
        cx,
        height,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn end_drag(hwnd: HWND, released: bool) {
    let Some(d) = app(|a| a.toolbar.drag.take()) else {
        return;
    };
    if released {
        ReleaseCapture();
    }
    app(|a| a.toolbar.pressed = None);
    InvalidateRect(hwnd, null(), 0);
    if d.moved {
        place(hwnd); // 拖到別的螢幕時，重新貼齊該螢幕的頂端 / 工作列
        save_placement(hwnd);
    } else if released && d.kind == DragKind::MoveHorizontal {
        toggle_menu(hwnd, BTN_SETTINGS); // 沒拖動 = 單純點一下九宮格
    }
}

unsafe fn save_placement(hwnd: HWND) {
    let wr = window_rect(hwnd);
    app(|a| {
        a.cfg.pos = Some((wr.left, wr.top));
        a.cfg.width = Some(wr.right - wr.left);
        a.cfg.save();
    });
}

/// 螢幕配置改變後，若工具列跑到畫面外就拉回預設位置
unsafe fn ensure_on_screen(hwnd: HWND) {
    let wr = window_rect(hwnd);
    if MonitorFromRect(&wr, MONITOR_DEFAULTTONULL).is_null() {
        let (x, y) = default_pos(wr.right - wr.left, app(|a| a.dpi));
        SetWindowPos(
            hwnd,
            null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        save_placement(hwnd);
    }
}

/// 在工作列上：被工作列蓋住就拉回最上層；也補回可能被別的程式拿掉的「置頂」屬性
unsafe fn raise_over_taskbar(hwnd: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0 {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
    }
    if covered_by_taskbar(hwnd) {
        // 已經是最上層視窗時 HWND_TOPMOST 不會改變順序，要用 HWND_TOP 才會移到最前面
        SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, flags);
    }
}

/// 前景視窗改變後：立即檢查一次，接著約 0.75 秒內密集檢查
unsafe fn start_raise_burst(hwnd: HWND) {
    raise_over_taskbar(hwnd);
    app(|a| a.toolbar.raise_ticks = RAISE_TICKS);
    SetTimer(hwnd, TIMER_RAISE, RAISE_INTERVAL_MS, None);
}

/// Explorer 重新啟動時廣播的訊息
fn taskbar_created_msg() -> u32 {
    use std::sync::OnceLock;
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w("TaskbarCreated").as_ptr()) })
}

unsafe fn keep_topmost(hwnd: HWND) {
    if popup_menu::open_button().is_none() {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

// ───────────────────────── 視窗程序 ─────────────────────────

fn x_of(lp: LPARAM) -> i32 {
    (lp & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT, // 點工具列不搶走目前應用程式的焦點
        WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT => {
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            ScreenToClient(hwnd, &mut pt);
            let cursor = match view().zone(hwnd, pt.x) {
                Zone::ResizeLeft | Zone::ResizeRight => IDC_SIZEWE,
                Zone::Grip => IDC_SIZEALL,
                Zone::Button(_) => IDC_ARROW,
            };
            SetCursor(LoadCursorW(null_mut(), cursor));
            1
        }
        WM_MOUSEMOVE => {
            if app(|a| a.toolbar.drag.is_some()) {
                drag_move(hwnd);
                return 0;
            }
            let hover = match view().zone(hwnd, x_of(lp)) {
                Zone::Button(i) => Some(i),
                _ => None,
            };
            let (changed, need_track) = app(|a| {
                let tb = &mut a.toolbar;
                let changed = tb.hover != hover;
                tb.hover = hover;
                (changed, !std::mem::replace(&mut tb.tracking, true))
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            app(|a| {
                a.toolbar.tracking = false;
                a.toolbar.hover = None;
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONDOWN => {
            match view().zone(hwnd, x_of(lp)) {
                Zone::ResizeLeft => begin_drag(hwnd, DragKind::ResizeLeft),
                Zone::ResizeRight => begin_drag(hwnd, DragKind::ResizeRight),
                Zone::Grip => begin_drag(hwnd, DragKind::MoveGrip),
                Zone::Button(BTN_SETTINGS) => {
                    // 九宮格：按住可左右拖曳；放開時沒移動才切換設定選單
                    app(|a| a.toolbar.pressed = Some(BTN_SETTINGS));
                    begin_drag(hwnd, DragKind::MoveHorizontal);
                    InvalidateRect(hwnd, null(), 0);
                }
                Zone::Button(i) => toggle_menu(hwnd, i),
            }
            0
        }
        WM_LBUTTONUP => {
            end_drag(hwnd, true);
            0
        }
        WM_CAPTURECHANGED => {
            end_drag(hwnd, false);
            0
        }
        WM_RBUTTONUP => {
            if let Zone::Button(i) = view().zone(hwnd, x_of(lp)) {
                popup_menu::close_all();
                match i {
                    BTN_PROGRAMS => category_editor::open(hwnd, Kind::Programs),
                    BTN_DOCUMENTS => category_editor::open(hwnd, Kind::Documents),
                    BTN_SETTINGS => open_menu(hwnd, BTN_SETTINGS),
                    _ => {}
                }
            }
            0
        }
        WM_MENU_CLOSE => {
            popup_menu::close_all();
            0
        }
        WM_MENU_KEY => {
            popup_menu::on_key(wp as u32);
            0
        }
        WM_FOREGROUND_CHANGED => {
            // 使用者切到別的視窗：收起選單，並確保工具列仍在最上層
            popup_menu::close_all();
            if app(|a| a.cfg.on_taskbar()) {
                // 點工作列 / 開關開始功能表後，工作列會蓋到我們上面：立刻拉回，不等低頻計時器
                start_raise_burst(hwnd);
            } else {
                keep_topmost(hwnd);
            }
            0
        }
        WM_TIMER => {
            let on_taskbar = app(|a| a.cfg.on_taskbar());
            if wp == TIMER_TOPMOST {
                if on_taskbar {
                    raise_over_taskbar(hwnd);
                } else {
                    keep_topmost(hwnd);
                }
            } else if wp == TIMER_RAISE {
                let left = app(|a| {
                    a.toolbar.raise_ticks = a.toolbar.raise_ticks.saturating_sub(1);
                    a.toolbar.raise_ticks
                });
                if on_taskbar {
                    raise_over_taskbar(hwnd);
                }
                if left == 0 || !on_taskbar {
                    KillTimer(hwnd, TIMER_RAISE);
                }
            }
            0
        }
        m if m == taskbar_created_msg() => {
            // Explorer 重新啟動：工作列是新的視窗，位置與 Z 順序都要重新來過
            place(hwnd);
            if app(|a| a.cfg.on_taskbar()) {
                start_raise_burst(hwnd);
            }
            0
        }
        WM_SETTINGCHANGE => {
            // 淺色/深色或強調色改變：不必重新啟動
            popup_menu::close_all();
            refresh_theme();
            apply_frame(hwnd);
            place(hwnd); // 工作列大小 / 位置也可能變了
            0
        }
        WM_DISPLAYCHANGE => {
            ensure_on_screen(hwnd);
            place(hwnd);
            0
        }
        WM_DPICHANGED => {
            let dpi = (wp & 0xFFFF) as i32;
            let r = &*(lp as *const RECT);
            popup_menu::close_all();
            icon_cache::clear();
            rebuild_fonts(dpi);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                bar_height(dpi),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            place(hwnd);
            0
        }
        WM_DESTROY => {
            popup_menu::close_all();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn foreground_event(
    _hook: *mut c_void,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let toolbar = app(|a| a.hwnd);
    if !toolbar.is_null() && hwnd != toolbar {
        PostMessageW(toolbar, WM_FOREGROUND_CHANGED, 0, 0);
    }
}

/// 建立並顯示工具列。失敗回傳 null。
pub unsafe fn create() -> HWND {
    let class = w(CLASS);
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = Some(wnd_proc);
    wc.hInstance = hinstance();
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);

    let dpi = GetDpiForSystem() as i32;
    rebuild_fonts(dpi);
    let (pos, width) = app(|a| (a.cfg.pos, a.cfg.width));
    let width = width
        .unwrap_or(scale(DEFAULT_WIDTH, dpi))
        .max(view().min_width());
    let (x, y) = pos.unwrap_or_else(|| default_pos(width, dpi));

    let hwnd = CreateWindowExW(
        // 置頂、不出現在工作列與 Alt+Tab、點擊時不搶焦點
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        class.as_ptr(),
        w(APP_NAME).as_ptr(),
        WS_POPUP,
        x,
        y,
        width,
        bar_height(dpi),
        null_mut(),
        null_mut(),
        hinstance(),
        null(),
    );
    if hwnd.is_null() {
        return hwnd;
    }
    app(|a| a.hwnd = hwnd);
    apply_frame(hwnd);

    // 視窗若落在不同 DPI 的螢幕上，依實際 DPI 重新調整
    let real_dpi = GetDpiForWindow(hwnd) as i32;
    if real_dpi != dpi {
        rebuild_fonts(real_dpi);
        resize(hwnd, width, bar_height(real_dpi));
    }
    ensure_on_screen(hwnd);
    place(hwnd);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);

    // 置頂主要靠「前景視窗改變」事件維持；計時器只是低頻率的保險
    SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        null_mut(),
        foreground_event,
        0,
        0,
        0,
    );
    hwnd
}
