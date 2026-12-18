//! Physical client pixels throughout: the same rectangles are painted and hit-tested.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool { Rect, Free, Window, Full, Close }

const TOOLS: [Tool; 5] = [Tool::Rect, Tool::Free, Tool::Window, Tool::Full, Tool::Close];

pub(super) struct Toolbar {
    pub bounds: RECT,
    cells: [RECT; 5],
    dpi: i32,
}

impl Toolbar {
    pub fn new(screen: RECT, dpi: i32) -> Self {
        let dpi = dpi.clamp(96, 480);
        let px = |v| (v * dpi + 48) / 96;
        let size = px(46).min((screen.right - screen.left - 12) / 5).max(1);
        let gap = px(8).min(size / 4);
        let width = 5 * size + gap;
        let left = screen.left + (screen.right - screen.left - width) / 2;
        let top = screen.top + px(8);
        let bounds = RECT { left, top, right: left + width, bottom: top + size };
        let cells = std::array::from_fn(|i| {
            let x = left + size * i as i32 + if i == 4 { gap } else { 0 };
            RECT { left: x, right: x + size, ..bounds }
        });
        Self { bounds, cells, dpi }
    }

    pub unsafe fn at_cursor(vx: i32, vy: i32) -> Self {
        use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut screen = if GetMonitorInfoW(mon, &mut mi) != 0 { mi.rcMonitor } else {
            RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }
        };
        OffsetRect(&mut screen, -vx, -vy);
        let (mut x, mut y) = (96, 96);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        Self::new(screen, x as i32)
    }

    pub fn hit(&self, pt: Pt) -> Option<Tool> {
        self.cells.iter().position(|r| contains(*r, pt)).map(|i| TOOLS[i])
    }

    pub unsafe fn draw(&self, dc: HDC, active: Tool, hover: Option<Tool>) {
        let brush = GetStockObject(DC_BRUSH) as HBRUSH;
        let fill = |r: RECT, color| {
            SetDCBrushColor(dc, color);
            FillRect(dc, &r, brush);
        };
        let scale = |v: i32| (v * self.dpi + 48) / 96;
        let r = self.bounds;
        fill(r, 0x262626);
        let x = (self.cells[3].right + self.cells[4].left) / 2;
        fill(RECT { left: x, right: x + 1, top: r.top + scale(10), bottom: r.bottom - scale(10) }, 0x686868);
        let pen = CreatePen(PS_SOLID, scale(1).max(1), 0xf7f7f7);
        let old = SelectObject(dc, pen);
        let hollow = SelectObject(dc, GetStockObject(NULL_BRUSH));
        for (tool, cell) in TOOLS.into_iter().zip(self.cells) {
            let hovered = hover == Some(tool);
            if hovered || active == tool {
                fill(cell, if hovered && tool == Tool::Close { 0x2311e8 } else if hovered { 0x555555 } else { 0x404040 });
            }
            if tool == active {
                fill(RECT { top: cell.bottom - scale(3), ..cell }, 0xffae4c);
            }
            let cx = (cell.left + cell.right) / 2;
            let cy = (cell.top + cell.bottom) / 2;
            let line = |x: i32, y: i32, a: i32, b: i32| {
                MoveToEx(dc, cx + x * self.dpi / 96, cy + y * self.dpi / 96, null_mut());
                LineTo(dc, cx + a * self.dpi / 96, cy + b * self.dpi / 96);
            };
            match tool {
                Tool::Rect => {
                    for sign in [-1, 1] {
                        for i in [-9, -4, 1, 6] { line(i, sign * 7, i + 4, sign * 7); }
                        for i in [-7, -2, 3] { line(sign * 9, i, sign * 9, i + 4); }
                    }
                }
                Tool::Free => {
                    Ellipse(dc, cx - scale(9), cy - scale(8), cx + scale(10), cy + scale(6));
                    Ellipse(dc, cx - scale(7), cy + scale(1), cx - scale(1), cy + scale(7));
                    line(-4, 6, -2, 10);
                    line(-2, 10, 3, 8);
                }
                Tool::Window => {
                    Rectangle(dc, cx - scale(9), cy - scale(7), cx + scale(9) + 1, cy + scale(7) + 1);
                    line(-9, -3, 9, -3);
                    line(5, -5, 7, -5);
                }
                Tool::Full => {
                    for a in [-1, 1] {
                        for b in [-1, 1] {
                            line(10*a, 8*b, 4*a, 8*b);
                            line(10*a, 8*b, 10*a, 2*b);
                        }
                    }
                }
                Tool::Close => { line(-7, -7, 8, 8); line(-7, 7, 8, -8); }
            }
        }
        SelectObject(dc, hollow);
        SelectObject(dc, old);
        DeleteObject(pen);
    }
}
