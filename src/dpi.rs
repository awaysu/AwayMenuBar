//! DPI 縮放。所有以 96 DPI 為基準的尺寸都經過這裡；
//! 已由 DPI-aware API 取得的實際像素不可再縮放。

/// 96 DPI 基準值 → 實際像素（四捨五入）
pub fn scale(value: i32, dpi: i32) -> i32 {
    ((value as i64 * dpi as i64 + 48) / 96) as i32
}

/// 同 `scale`，再乘上百分比（用於「下拉選單文字大小」倍率）
pub fn scale_pct(value: i32, pct: i32, dpi: i32) -> i32 {
    ((value as i64 * pct as i64 * dpi as i64 + 4800) / 9600) as i32
}
