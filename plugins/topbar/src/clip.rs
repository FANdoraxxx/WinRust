//! Win+Shift+S: one frozen desktop, a DPI-aware toolbar and four capture modes.
//! All session resources live on the clipper's thread until capture or cancel.
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// The file name of the last saved region, for the bar's notice (taken by `clip_notice`).
pub static DONE: Mutex<Option<String>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

mod toolbar;
#[cfg(test)]
mod tests;
use toolbar::{Tool, Toolbar};
type Pt = (i32, i32);

fn contains(r: RECT, (x, y): Pt) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn rect(a: Pt, b: Pt) -> RECT {
    RECT { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0), bottom: a.1.max(b.1) }
}

struct St {
    orig: HBITMAP,
    dim: HBITMAP,
    ui: Selection,
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

struct Selection {
    bounds: RECT,
    bar: Toolbar,
    tool: Tool,
    hover: Option<Tool>,
    pressed: Option<Tool>,
    drag: Option<Pt>,
    region: Option<RECT>,
    path: Vec<POINT>,
    windows: Vec<RECT>,
}

enum Action { Stay, Cancel, Save(RECT) }

impl Selection {
    fn new(w: i32, h: i32, bar: Toolbar) -> Self {
        Self {
            bounds: rect((0, 0), (w, h)), bar, tool: Tool::Rect, hover: None, pressed: None,
            drag: None, region: None, path: Vec::new(), windows: Vec::new(),
        }
    }

    fn window(&self, pt: Pt) -> Option<RECT> {
        self.windows.iter().copied().find(|r| contains(*r, pt))
    }

    fn down(&mut self, pt: Pt) {
        self.pressed = self.bar.hit(pt);
        if contains(self.bar.bounds, pt) { return; }
        self.drag = Some(pt);
        self.hover = None;
        self.path.clear();
        self.region = None;
        self.motion(pt);
    }

    fn motion(&mut self, pt: Pt) {
        if let Some(start) = self.drag {
            let (x, y) = (pt.0.clamp(0, self.bounds.right), pt.1.clamp(0, self.bounds.bottom));
            match self.tool {
                Tool::Free => {
                    if self.path.last().is_some_and(|p| (p.x, p.y) == (x, y)) { return; }
                    self.path.push(POINT { x, y });
                    let r = self.region.unwrap_or(rect(start, start));
                    self.region = Some(RECT { left: r.left.min(x), top: r.top.min(y), right: r.right.max(x), bottom: r.bottom.max(y) });
                }
                Tool::Rect => self.region = Some(rect(start, (x, y))),
                Tool::Window => self.region = self.window(pt),
                _ => {}
            }
        } else {
            self.hover = self.bar.hit(pt);
            if self.tool == Tool::Window {
                self.region = if contains(self.bar.bounds, pt) { None } else { self.window(pt) };
            }
        }
    }

    fn up(&mut self, pt: Pt) -> Action {
        if let Some(button) = self.pressed.take() {
            if self.bar.hit(pt) != Some(button) { return Action::Stay; }
            match button {
                Tool::Full => return Action::Save(self.bounds),
                Tool::Close => return Action::Cancel,
                _ => {
                    self.tool = button;
                    self.region = None;
                    self.path.clear();
                    return Action::Stay;
                }
            }
        }
        if self.drag.is_none() { return Action::Stay; }
        self.motion(pt); // the last mouse move can be coalesced
        self.drag = None;
        if let Some(r) = self.region && r.right - r.left >= 3 && r.bottom - r.top >= 3
            && (self.tool != Tool::Free || self.path.len() >= 3)
        {
            return Action::Save(r);
        }
        self.region = None;
        self.path.clear();
        Action::Stay
    }
}

// One Z-ordered snapshot for the frozen screen. No WindowFromPoint on the overlay,
// no cross-process rendering, and no system calls when moving over the same window.
unsafe fn targets(overlay: HWND, bounds: RECT) -> Vec<RECT> {
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> i32 {
        if h == (*(lp as *mut (HWND, Vec<RECT>))).0 || IsWindowVisible(h) == 0 || IsIconic(h) != 0 || h == GetShellWindow()
            || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0 { return 1; }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 { return 1; }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut r as *mut RECT).cast(), size_of::<RECT>() as u32) != 0
            && GetWindowRect(h, &mut r) == 0 { return 1; }
        (*(lp as *mut (HWND, Vec<RECT>))).1.push(r);
        1
    }
    let mut origin = POINT::default();
    ClientToScreen(overlay, &mut origin);
    let mut data = (overlay, Vec::<RECT>::new());
    EnumWindows(Some(collect), (&mut data as *mut (HWND, Vec<RECT>)) as isize);
    let mut list = data.1;
    list.retain_mut(|r| {
        OffsetRect(r, -origin.x, -origin.y);
        let src = *r;
        IntersectRect(r, &src, &bounds) != 0 && r.right - r.left >= 3 && r.bottom - r.top >= 3
    });
    list
}

pub fn start() {
    if BUSY.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        unsafe { run() };
        BUSY.store(false, Relaxed);
    });
}

unsafe fn run() {
    // physical pixels on every monitor: with system awareness a secondary monitor at another scale is cut short (#77)
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _);
    let (vx, vy, w, h) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
    if w <= 0 || h <= 0 {
        return;
    }
    let ui = Selection::new(w, h, Toolbar::at_cursor(vx, vy));
    let scr = GetDC(null_mut());
    if scr.is_null() { return; }
    let (mem, dd, one) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let (orig, dim, black) = (CreateCompatibleBitmap(scr, w, h), CreateCompatibleBitmap(scr, w, h), CreateCompatibleBitmap(scr, 1, 1));
    if [mem, dd, one, orig, dim, black].iter().any(|p| p.is_null()) {
        for d in [mem, dd, one] { DeleteDC(d); }
        for b in [orig, dim, black] { DeleteObject(b); }
        ReleaseDC(null_mut(), scr);
        return;
    }
    let (o1, o2, o3) = (SelectObject(mem, orig), SelectObject(dd, dim), SelectObject(one, black));
    let captured = BitBlt(mem, 0, 0, w, h, scr, vx, vy, SRCCOPY | 0x4000_0000); // CAPTUREBLT: layered windows too
    let copied = BitBlt(dd, 0, 0, w, h, mem, 0, 0, SRCCOPY);
    PatBlt(one, 0, 0, 1, 1, BLACKNESS);
    AlphaBlend(dd, 0, 0, w, h, one, 0, 0, 1, 1, BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 110, AlphaFormat: 0 });
    SelectObject(mem, o1);
    SelectObject(dd, o2);
    SelectObject(one, o3);
    for d in [mem, dd, one] {
        DeleteDC(d);
    }
    DeleteObject(black);
    ReleaseDC(null_mut(), scr);
    if captured == 0 || copied == 0 {
        DeleteObject(orig);
        DeleteObject(dim);
        return;
    }
    ST.set(Some(St { orig, dim, ui }));

    let (cls, hi) = (super::wide("WinRustClip"), GetModuleHandleW(null()));
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = hi;
    wc.hCursor = LoadCursorW(null_mut(), IDC_CROSS);
    wc.lpszClassName = cls.as_ptr();
    RegisterClassW(&wc); // 0 when it exists already (a second clip): fine
    let hw = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, cls.as_ptr(), null(), WS_POPUP, vx, vy, w, h, null_mut(), null_mut(), hi, null());
    if !hw.is_null() {
        // Windows may adjust a new popup at a DPI boundary; enforce the physical virtual rectangle.
        SetWindowPos(hw, HWND_TOPMOST, vx, vy, w, h, SWP_SHOWWINDOW);
        super::force_fg(hw);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    DeleteObject(orig);
    DeleteObject(dim);
    ST.set(None);
}

unsafe fn paint(hw: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hw, &mut ps);
    let p = ps.rcPaint;
    ST.with_borrow(|state| {
        let Some(s) = state else { return };
        let ui = &s.ui;
        let mem = CreateCompatibleDC(dc);
        let old = SelectObject(mem, s.dim);
        let copy = |r: RECT| BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, mem, r.left, r.top, SRCCOPY);
        if let Some(r) = ui.region && ui.tool != Tool::Free {
            // Draw disjoint bright/dark pixels. No full-screen scratch bitmap on mouse moves.
            let saved = SaveDC(dc);
            if saved != 0 {
                ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom);
                copy(p);
                RestoreDC(dc, saved);
            } else { copy(p); }
            let mut area = RECT::default();
            if IntersectRect(&mut area, &r, &p) != 0 {
                SelectObject(mem, s.orig);
                copy(area);
            }
            FrameRect(dc, &r, GetStockObject(WHITE_BRUSH) as HBRUSH);
        } else {
            copy(p);
            if ui.path.len() > 1 {
                let pen = SelectObject(dc, GetStockObject(WHITE_PEN));
                Polyline(dc, ui.path.as_ptr(), ui.path.len() as i32);
                SelectObject(dc, pen);
            }
        }
        SelectObject(mem, old);
        DeleteDC(mem);
        if ui.drag.is_none() && RectVisible(dc, &ui.bar.bounds) != 0 {
            ui.bar.draw(dc, ui.tool, ui.hover);
        }
    });
    EndPaint(hw, &ps);
}

fn coords(r: RECT) -> [i32; 4] { [r.left, r.top, r.right, r.bottom] }

unsafe fn input(hw: HWND, msg: u32, pt: Pt) -> Action {
    // Enumerate outside the mutable borrow: DWM/User32 calls may re-enter the window procedure.
    let windows = if msg == WM_LBUTTONUP {
        ST.with_borrow(|s| s.as_ref().and_then(|s| (s.ui.pressed == Some(Tool::Window)
            && s.ui.bar.hit(pt) == Some(Tool::Window) && s.ui.windows.is_empty()).then_some(s.ui.bounds)))
            .map(|bounds| targets(hw, bounds))
    } else { None };
    ST.with_borrow_mut(|state| {
        let Some(s) = state else { return Action::Cancel };
        let ui = &mut s.ui;
        if let Some(windows) = windows { ui.windows = windows; }
        let old = ui.region;
        let button = (ui.hover, ui.tool, ui.drag.is_some());
        let prev = ui.path.last().copied();
        let action = match msg {
            WM_LBUTTONDOWN => { ui.down(pt); Action::Stay }
            WM_LBUTTONUP => ui.up(pt),
            _ => { ui.motion(pt); Action::Stay }
        };
        if !matches!(action, Action::Stay) { return action; }
        let dirty = |r: RECT| { InvalidateRect(hw, &r, 0); };
        if button != (ui.hover, ui.tool, ui.drag.is_some()) { dirty(ui.bar.bounds); }
        if ui.tool == Tool::Free && ui.drag.is_some() {
            if let (Some(a), Some(b)) = (prev, ui.path.last()) {
                let mut edge = rect((a.x, a.y), (b.x, b.y));
                InflateRect(&mut edge, 2, 2);
                dirty(edge);
            }
        } else if old.map(coords) != ui.region.map(coords) {
            // Only the strips outside the common interior need a repaint.
            let mut inner = RECT::default();
            if let (Some(a), Some(b)) = (old, ui.region)
                && IntersectRect(&mut inner, &a, &b) != 0 && InflateRect(&mut inner, -1, -1) != 0
                && IsRectEmpty(&inner) == 0
            {
                for r in [a, b] {
                    dirty(RECT { bottom: inner.top, ..r });
                    dirty(RECT { top: inner.bottom, ..r });
                    dirty(RECT { right: inner.left, top: inner.top, bottom: inner.bottom, ..r });
                    dirty(RECT { left: inner.right, top: inner.top, bottom: inner.bottom, ..r });
                }
            } else {
                if let Some(r) = old { dirty(r); }
                if let Some(r) = ui.region { dirty(r); }
            }
        }
        action
    })
}

// Copy from the unmodified frozen bitmap. A lasso uses the entire path, with white
// outside the polygon. A failed or empty mask must never export the bounding box.
unsafe fn crop(orig: HBITMAP, r: RECT, path: &[POINT]) -> HBITMAP {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let scr = GetDC(null_mut());
    if scr.is_null() { return null_mut(); }
    let (src, dst) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let piece = CreateCompatibleBitmap(scr, w, h);
    ReleaseDC(null_mut(), scr);
    let valid = !orig.is_null() && !piece.is_null() && !src.is_null() && !dst.is_null()
        && !SelectObject(src, orig).is_null() && !SelectObject(dst, piece).is_null();
    let masked = valid && (path.is_empty() || {
        let mask = CreatePolygonRgn(path.as_ptr(), path.len() as i32, ALTERNATE);
        let ok = !mask.is_null() && OffsetRgn(mask, -r.left, -r.top) > NULLREGION
            && PatBlt(dst, 0, 0, w, h, WHITENESS) != 0 && SelectClipRgn(dst, mask) > NULLREGION;
        if !mask.is_null() { DeleteObject(mask); }
        ok
    });
    let ok = masked && BitBlt(dst, 0, 0, w, h, src, r.left, r.top, SRCCOPY) != 0;
    DeleteDC(src);
    DeleteDC(dst);
    if ok { piece } else { DeleteObject(piece); null_mut() }
}

unsafe fn finish(hw: HWND, r: RECT) {
    let piece = ST.with_borrow(|s| s.as_ref().map_or(null_mut(), |s| crop(s.orig, r, &s.ui.path)));
    DestroyWindow(hw);
    if !piece.is_null() && let Some(name) = super::save_bitmap(piece) {
        if let Ok(mut d) = DONE.lock() { *d = Some(name); }
        PostMessageW(super::BAR.load(Relaxed) as HWND, super::SNIP, 2, 0);
    }
}

unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pt = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => { paint(hw); 0 }
        WM_SETCURSOR => {
            let mut p = POINT::default();
            GetCursorPos(&mut p);
            ScreenToClient(hw, &mut p);
            let arrow = ST.with_borrow(|s| s.as_ref().is_some_and(|s| s.ui.drag.is_none()
                && (s.ui.tool == Tool::Window || contains(s.ui.bar.bounds, (p.x, p.y)))));
            SetCursor(LoadCursorW(null_mut(), if arrow { IDC_ARROW } else { IDC_CROSS }));
            1
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
            if msg == WM_LBUTTONDOWN { SetCapture(hw); }
            let action = input(hw, msg, pt);
            if msg == WM_LBUTTONUP && GetCapture() == hw { ReleaseCapture(); }
            match action {
                Action::Stay => {}
                Action::Cancel => { DestroyWindow(hw); }
                Action::Save(r) => finish(hw, r),
            }
            0
        }
        WM_CAPTURECHANGED if ST.with_borrow(|s| s.as_ref().is_some_and(|s| s.ui.drag.is_some() || s.ui.pressed.is_some())) => {
            DestroyWindow(hw);
            0
        }
        WM_RBUTTONDOWN | WM_DISPLAYCHANGE | WM_CANCELMODE => { DestroyWindow(hw); 0 }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => { DestroyWindow(hw); 0 }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}
