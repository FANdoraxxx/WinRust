//! The compact Windows 10 taskbar. Geometry follows NativeShell/bar.h (96 DPI).
use super::*;

pub(super) fn enabled() -> bool { style() == Style::Win10 }

pub(super) unsafe fn logo(dc: HDC, r: RECT, hot: bool) {
    // Four panes in perspective; keep the central gap aligned to physical pixels.
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let s = icon_sc(9).min((r.right - r.left) / 2 - 1).min((r.bottom - r.top) / 2 - 1).max(4);
    let gap = sc(1).max(1);
    let split = cx - s / 6;
    let pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
    let prev = SetDCBrushColor(dc, if hot { rgb(0, 174, 239) } else { pal().text });
    for (x, end, lo, hi) in [(cx - s, split, s * 3 / 4, s * 8 / 9), (split + gap, cx + s, s * 8 / 9, s + 1)] {
        for dir in [-1, 1] {
            let y = cy + if dir == 1 { gap } else { 0 };
            let poly = [POINT { x, y }, POINT { x: end, y }, POINT { x: end, y: cy + dir * hi }, POINT { x, y: cy + dir * lo }];
            Polygon(dc, poly.as_ptr(), 4);
        }
    }
    SetDCBrushColor(dc, prev);
    SelectObject(dc, brush);
    SelectObject(dc, pen);
}

pub(super) unsafe fn underline(dc: HDC, r: RECT, count: usize, active: bool, hot: bool) {
    if count == 0 { return; }
    let inset = if active || hot { 0 } else { sc(4) };
    if count > 1 {
        fill(dc, RECT { left: r.right - sc(3), ..r }, rgb(105, 105, 105), 0);
    }
    let color = if active { rgb(198, 198, 198) } else { rgb(166, 166, 166) };
    fill(dc, RECT { left: r.left + inset, right: r.right - inset, top: r.bottom - sc(2).max(1), ..r }, color, 0);
}
