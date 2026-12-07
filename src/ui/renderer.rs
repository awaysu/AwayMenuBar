//! 繪圖：GDI（文字、矩形）＋ GDI+（反鋸齒的圓角、圓點與向量圖示）。

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;

use crate::theme::hex;

// GDI+ 平面 API（直接宣告，不依賴 crate 版本的型別）
#[repr(C)]
struct StartupInput {
    version: u32,
    debug_callback: *const c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PointF {
    x: f32,
    y: f32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: *mut c_void) -> i32;
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipCreateSolidFill(argb: u32, brush: *mut *mut c_void) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;
    fn GdipFillEllipse(
        graphics: *mut c_void,
        brush: *mut c_void,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    ) -> i32;
    fn GdipCreatePath(fill_mode: i32, path: *mut *mut c_void) -> i32;
    fn GdipDeletePath(path: *mut c_void) -> i32;
    fn GdipAddPathArc(
        path: *mut c_void,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        start: f32,
        sweep: f32,
    ) -> i32;
    fn GdipAddPathLine(path: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipAddPathPolygon(path: *mut c_void, points: *const PointF, count: i32) -> i32;
    fn GdipClosePathFigure(path: *mut c_void) -> i32;
    fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> i32;
    fn GdipCreatePen1(argb: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;
    fn GdipDrawPath(graphics: *mut c_void, pen: *mut c_void, path: *mut c_void) -> i32;
}

/// 程式啟動時呼叫一次
pub unsafe fn startup() {
    let input = StartupInput {
        version: 1,
        debug_callback: std::ptr::null(),
        suppress_background_thread: 0,
        suppress_external_codecs: 0,
    };
    let mut token = 0usize;
    GdiplusStartup(&mut token, &input, null_mut());
}

/// COLORREF → 不透明 ARGB
fn argb(color: u32) -> u32 {
    0xFF00_0000 | ((color & 0xFF) << 16) | (color & 0xFF00) | ((color >> 16) & 0xFF)
}

/// 包住一個 HDC 的 GDI+ 繪圖物件（反鋸齒）。drop 時釋放。
pub struct Gfx(*mut c_void);

impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                GdipDeleteGraphics(self.0);
            }
        }
    }
}

impl Gfx {
    pub unsafe fn new(hdc: HDC) -> Gfx {
        let mut g = null_mut();
        GdipCreateFromHDC(hdc, &mut g);
        if !g.is_null() {
            GdipSetSmoothingMode(g, 4); // AntiAlias
            GdipSetPixelOffsetMode(g, 4); // Half：座標對齊像素邊緣
        }
        Gfx(g)
    }

    unsafe fn fill_path(&self, path: *mut c_void, color: u32) {
        let mut brush = null_mut();
        GdipCreateSolidFill(argb(color), &mut brush);
        GdipFillPath(self.0, brush, path);
        GdipDeleteBrush(brush);
    }

    unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut c_void {
        let mut path = null_mut();
        GdipCreatePath(0, &mut path);
        let d = (r * 2.0).min(w).min(h).max(0.01);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        path
    }

    pub unsafe fn fill_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
        let path = Self::round_path(x, y, w, h, r);
        self.fill_path(path, color);
        GdipDeletePath(path);
    }

    /// 圓角外框；線畫在矩形「內側」
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn stroke_round(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        width: f32,
        color: u32,
    ) {
        let half = width / 2.0;
        let path = Self::round_path(
            x + half,
            y + half,
            w - width,
            h - width,
            (r - half).max(0.5),
        );
        let mut pen = null_mut();
        GdipCreatePen1(argb(color), width, 2, &mut pen); // UnitPixel
        GdipDrawPath(self.0, pen, path);
        GdipDeletePen(pen);
        GdipDeletePath(path);
    }

    pub unsafe fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: u32) {
        let mut brush = null_mut();
        GdipCreateSolidFill(argb(color), &mut brush);
        GdipFillEllipse(self.0, brush, cx - r, cy - r, r * 2.0, r * 2.0);
        GdipDeleteBrush(brush);
    }

    pub unsafe fn fill_poly(&self, pts: &[(f32, f32)], color: u32) {
        let pts: Vec<PointF> = pts.iter().map(|&(x, y)| PointF { x, y }).collect();
        let mut path = null_mut();
        GdipCreatePath(0, &mut path);
        GdipAddPathPolygon(path, pts.as_ptr(), pts.len() as i32);
        self.fill_path(path, color);
        GdipDeletePath(path);
    }

    /// 折線（不封閉）
    pub unsafe fn polyline(&self, pts: &[(f32, f32)], width: f32, color: u32) {
        let mut path = null_mut();
        GdipCreatePath(0, &mut path);
        for pair in pts.windows(2) {
            GdipAddPathLine(path, pair[0].0, pair[0].1, pair[1].0, pair[1].1);
        }
        let mut pen = null_mut();
        GdipCreatePen1(argb(color), width, 2, &mut pen);
        GdipDrawPath(self.0, pen, path);
        GdipDeletePen(pen);
        GdipDeletePath(path);
    }

    // ───────────── 向量圖示（x, y 為左上角，s 為邊長） ─────────────

    /// 常用：金色五角星
    pub unsafe fn icon_star(&self, x: f32, y: f32, s: f32) {
        let (cx, cy) = (x + s / 2.0, y + s * 0.54);
        let pts: Vec<(f32, f32)> = (0..10)
            .map(|i| {
                let r = if i % 2 == 0 { s * 0.56 } else { s * 0.24 };
                let a = (-90.0 + i as f32 * 36.0).to_radians();
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect();
        self.fill_poly(&pts, hex(0xF2A33A));
    }

    /// 程式：四格應用程式圖示（藍色為主，右下一格橘色）
    pub unsafe fn icon_programs(&self, x: f32, y: f32, s: f32) {
        let cell = s * 0.44;
        let far = s - cell;
        let r = s * 0.09;
        self.fill_round(x, y, cell, cell, r, hex(0x0078D4));
        self.fill_round(x + far, y, cell, cell, r, hex(0x4BA0E8));
        self.fill_round(x, y + far, cell, cell, r, hex(0x4BA0E8));
        self.fill_round(x + far, y + far, cell, cell, r, hex(0xF2A33A));
    }

    /// 文件：藍色文件（右上折角、三條文字線）
    pub unsafe fn icon_documents(&self, x: f32, y: f32, s: f32) {
        let (l, r, t, b) = (x + s * 0.14, x + s * 0.86, y, y + s);
        let fold = s * 0.30;
        self.fill_poly(
            &[(l, t), (r - fold, t), (r, t + fold), (r, b), (l, b)],
            hex(0x2B88D8),
        );
        self.fill_poly(
            &[(r - fold, t), (r - fold, t + fold), (r, t + fold)],
            hex(0xA9D3F5),
        );
        let line_h = (s * 0.07).max(1.0);
        for fy in [0.50, 0.66, 0.82] {
            let ly = y + s * fy;
            self.fill_poly(
                &[
                    (l + s * 0.14, ly),
                    (r - s * 0.14, ly),
                    (r - s * 0.14, ly + line_h),
                    (l + s * 0.14, ly + line_h),
                ],
                hex(0xFFFFFF),
            );
        }
    }

    /// 設定：3×3 九宮格圓點
    pub unsafe fn icon_dots(&self, x: f32, y: f32, s: f32, color: u32) {
        let step = s / 3.0;
        let r = s * 0.105;
        for row in 0..3 {
            for col in 0..3 {
                self.fill_circle(
                    x + step * (col as f32 + 0.5),
                    y + step * (row as f32 + 0.5),
                    r,
                    color,
                );
            }
        }
    }

    /// 解鎖時的拖曳把手：2×4 圓點，畫在 (x, y, w, h) 範圍的中央
    pub unsafe fn grip(&self, x: f32, y: f32, w: f32, h: f32, unit: f32, color: u32) {
        let (r, step) = (unit, unit * 4.0);
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        for row in 0..4 {
            for col in 0..2 {
                self.fill_circle(
                    cx + (col as f32 - 0.5) * step,
                    cy + (row as f32 - 1.5) * step,
                    r,
                    color,
                );
            }
        }
    }

    /// 子選單箭頭「›」，畫在以 (cx, cy) 為中心、高 `size` 的範圍
    pub unsafe fn chevron_right(&self, cx: f32, cy: f32, size: f32, width: f32, color: u32) {
        let (hw, hh) = (size * 0.25, size * 0.5);
        self.polyline(
            &[(cx - hw, cy - hh), (cx + hw, cy), (cx - hw, cy + hh)],
            width,
            color,
        );
    }

    /// 捲動提示的三角形（`up` = 向上）
    pub unsafe fn triangle(&self, cx: f32, cy: f32, size: f32, up: bool, color: u32) {
        let (hw, hh) = (size * 0.5, size * 0.28);
        if up {
            self.fill_poly(
                &[(cx - hw, cy + hh), (cx + hw, cy + hh), (cx, cy - hh)],
                color,
            );
        } else {
            self.fill_poly(
                &[(cx - hw, cy - hh), (cx + hw, cy - hh), (cx, cy + hh)],
                color,
            );
        }
    }
}

// ───────────── GDI ─────────────

pub unsafe fn fill_rect(hdc: HDC, rc: &RECT, color: u32) {
    let br = CreateSolidBrush(color);
    FillRect(hdc, rc, br);
    DeleteObject(br);
}

/// 畫一段文字（`text` 為以 NUL 結尾的 UTF-16）；永遠單行、垂直置中、不解讀 & 字元
pub unsafe fn draw_text(hdc: HDC, font: HFONT, color: u32, rc: &RECT, text: &[u16], flags: u32) {
    let old = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT as _);
    SetTextColor(hdc, color);
    let mut r = *rc;
    DrawTextW(
        hdc,
        text.as_ptr(),
        -1,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | flags,
    );
    SelectObject(hdc, old);
}

/// 量文字寬度（像素）
pub unsafe fn text_width(hdc: HDC, font: HFONT, text: &[u16]) -> i32 {
    let old = SelectObject(hdc, font);
    let mut sz: SIZE = std::mem::zeroed();
    let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    GetTextExtentPoint32W(hdc, text.as_ptr(), len as i32, &mut sz);
    SelectObject(hdc, old);
    sz.cx
}

/// Double buffering：建立與 `hdc` 相容、大小為 w×h 的記憶體 DC。
/// 用完呼叫 `finish` 貼回並釋放。
pub struct Buffer {
    pub dc: HDC,
    target: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

impl Buffer {
    pub unsafe fn new(target: HDC, w: i32, h: i32) -> Buffer {
        let dc = CreateCompatibleDC(target);
        let bitmap = CreateCompatibleBitmap(target, w.max(1), h.max(1));
        let old = SelectObject(dc, bitmap);
        Buffer {
            dc,
            target,
            bitmap,
            old,
            w,
            h,
        }
    }

    pub unsafe fn finish(self) {
        BitBlt(self.target, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY);
        SelectObject(self.dc, self.old);
        DeleteObject(self.bitmap);
        DeleteDC(self.dc);
    }
}
