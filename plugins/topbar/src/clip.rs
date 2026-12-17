//! Win+Shift+S: the region clipper. The desktop is copied once, shown dimmed on a full-screen window, and the rectangle the
//! user drags stays bright. On release that region goes to the clipboard and to Pictures\Screenshots (like PrtSc does);
//! Esc or the right button cancels. It has its own thread and message loop, so a busy bar cannot stall it.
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

struct St {
    orig: HBITMAP,
    dim: HBITMAP,
    w: i32,
    h: i32,
    tool: Tool,
    hover: Option<Tool>,
    from: Option<(i32, i32)>,
    to: (i32, i32),
    path: Vec<(i32, i32)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Rect,
    Free,
    Window,
    Full,
}

const TOOL_W: i32 = 48;
const TOOL_H: i32 = 38;
const TOOL_GAP: i32 = 4;
const TOOL_PAD: i32 = 8;

fn toolbar_rect(w: i32) -> RECT {
    let width = TOOL_PAD * 2 + TOOL_W * 4 + TOOL_GAP * 3;
    RECT { left: (w - width) / 2, top: 18, right: (w + width) / 2, bottom: 18 + TOOL_H + TOOL_PAD * 2 }
}

fn tool_rect(w: i32, tool: Tool) -> RECT {
    let bar = toolbar_rect(w);
    let i = match tool { Tool::Rect => 0, Tool::Free => 1, Tool::Window => 2, Tool::Full => 3 };
    let left = bar.left + TOOL_PAD + i * (TOOL_W + TOOL_GAP);
    RECT { left, top: bar.top + TOOL_PAD, right: left + TOOL_W, bottom: bar.top + TOOL_PAD + TOOL_H }
}

fn tool_at(w: i32, x: i32, y: i32) -> Option<Tool> {
    [Tool::Rect, Tool::Free, Tool::Window, Tool::Full].into_iter().find(|&t| {
        let r = tool_rect(w, t);
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    })
}

thread_local! {
    static ST: RefCell<Option<St>> = const { RefCell::new(None) };
}

/// The rectangle between two corners, whichever way it was dragged.
fn rect(a: (i32, i32), b: (i32, i32)) -> RECT {
    RECT { left: a.0.min(b.0), top: a.1.min(b.1), right: a.0.max(b.0), bottom: a.1.max(b.1) }
}

fn sel() -> Option<RECT> {
    ST.with_borrow(|s| s.as_ref().and_then(|s| s.from.map(|f| rect(f, s.to))))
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
    let scr = GetDC(null_mut());
    let (mem, dd, one) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let (orig, dim, black) = (CreateCompatibleBitmap(scr, w, h), CreateCompatibleBitmap(scr, w, h), CreateCompatibleBitmap(scr, 1, 1));
    let (o1, o2, o3) = (SelectObject(mem, orig), SelectObject(dd, dim), SelectObject(one, black));
    BitBlt(mem, 0, 0, w, h, scr, vx, vy, SRCCOPY | 0x4000_0000); // CAPTUREBLT: layered windows too
    BitBlt(dd, 0, 0, w, h, mem, 0, 0, SRCCOPY);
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
    ST.set(Some(St { orig, dim, w, h, tool: Tool::Rect, hover: None, from: None, to: (0, 0), path: Vec::new() }));

    let (cls, hi) = (super::wide("WinRustClip"), GetModuleHandleW(null()));
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = hi;
    wc.hCursor = LoadCursorW(null_mut(), IDC_CROSS);
    wc.lpszClassName = cls.as_ptr();
    RegisterClassW(&wc); // 0 when it exists already (a second clip): fine
    let hw = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, cls.as_ptr(), null(), WS_POPUP | WS_VISIBLE, vx, vy, w, h, null_mut(), null_mut(), hi, null());
    if !hw.is_null() {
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
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hw, &mut ps);
    let p = ps.rcPaint;
    // off screen first: the selection flashed dark before it was drawn bright again (#224)
    let (hdc, back) = (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, (p.right - p.left).max(1), (p.bottom - p.top).max(1)));
    let old_back = SelectObject(hdc, back);
    SetWindowOrgEx(hdc, p.left, p.top, null_mut());
    let mem = CreateCompatibleDC(hdc);
    let (dim, orig) = ST.with_borrow(|s| s.as_ref().map(|s| (s.dim, s.orig))).unwrap_or((null_mut(), null_mut()));
    let old = SelectObject(mem, dim);
    BitBlt(hdc, p.left, p.top, p.right - p.left, p.bottom - p.top, mem, p.left, p.top, SRCCOPY);
    if let Some(r) = sel() {
        // the bright part: the selection within the dirty area
        let (l, t, rr, b) = (r.left.max(p.left), r.top.max(p.top), r.right.min(p.right), r.bottom.min(p.bottom));
        SelectObject(mem, orig);
        if rr > l && b > t {
            BitBlt(hdc, l, t, rr - l, b - t, mem, l, t, SRCCOPY);
        }
        FrameRect(hdc, &RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 }, GetStockObject(WHITE_BRUSH) as HBRUSH);
    }
    // The toolbar is drawn into the same already-dimmed surface: no child windows,
    // timers, compositor effects or extra processes are needed while the clipper is idle.
    if let Some((tool, hover, width)) = ST.with_borrow(|s| s.as_ref().map(|s| (s.tool, s.hover, s.w))) {
        let bar = toolbar_rect(width);
        let shadow = CreateSolidBrush(rgb(0, 0, 0));
        let old_shadow = SelectObject(hdc, shadow);
        RoundRect(hdc, bar.left + 2, bar.top + 2, bar.right + 2, bar.bottom + 2, 12, 12);
        SelectObject(hdc, old_shadow);
        DeleteObject(shadow);
        let panel = CreateSolidBrush(rgb(32, 32, 32));
        let old_brush = SelectObject(hdc, panel);
        RoundRect(hdc, bar.left, bar.top, bar.right, bar.bottom, 12, 12);
        SelectObject(hdc, old_brush);
        DeleteObject(panel);
        for t in [Tool::Rect, Tool::Free, Tool::Window, Tool::Full] {
            let r = tool_rect(width, t);
            let selected = t == tool;
            let hovered = hover == Some(t);
            let brush = CreateSolidBrush(if selected { rgb(70, 70, 70) } else if hovered { rgb(55, 55, 55) } else { rgb(32, 32, 32) });
            let old = SelectObject(hdc, brush);
            RoundRect(hdc, r.left, r.top, r.right, r.bottom, 8, 8);
            SelectObject(hdc, old);
            DeleteObject(brush);
            draw_icon(hdc, r, t, rgb(245, 245, 245));
        }
    }
    SelectObject(mem, old);
    DeleteDC(mem);
    BitBlt(wdc, p.left, p.top, p.right - p.left, p.bottom - p.top, hdc, p.left, p.top, SRCCOPY);
    SelectObject(hdc, old_back);
    DeleteObject(back);
    DeleteDC(hdc);
    EndPaint(hw, &ps);
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}

unsafe fn draw_icon(hdc: HDC, r: RECT, tool: Tool, color: COLORREF) {
    let pen = CreatePen(PS_SOLID, 2, color);
    let old = SelectObject(hdc, pen);
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    match tool {
        Tool::Rect => {
            Rectangle(hdc, cx - 9, cy - 7, cx + 9, cy + 7);
        }
        Tool::Free => {
            MoveToEx(hdc, cx - 10, cy + 5, null_mut());
            LineTo(hdc, cx - 5, cy - 6);
            LineTo(hdc, cx + 2, cy + 5);
            LineTo(hdc, cx + 10, cy - 5);
        }
        Tool::Window => {
            Rectangle(hdc, cx - 9, cy - 6, cx + 8, cy + 8);
            MoveToEx(hdc, cx - 5, cy - 9, null_mut());
            LineTo(hdc, cx + 11, cy - 9);
            LineTo(hdc, cx + 11, cy + 5);
        }
        Tool::Full => {
            MoveToEx(hdc, cx - 10, cy - 4, null_mut()); LineTo(hdc, cx - 10, cy - 10); LineTo(hdc, cx - 4, cy - 10);
            MoveToEx(hdc, cx + 4, cy - 10, null_mut()); LineTo(hdc, cx + 10, cy - 10); LineTo(hdc, cx + 10, cy - 4);
            MoveToEx(hdc, cx - 10, cy + 4, null_mut()); LineTo(hdc, cx - 10, cy + 10); LineTo(hdc, cx - 4, cy + 10);
            MoveToEx(hdc, cx + 4, cy + 10, null_mut()); LineTo(hdc, cx + 10, cy + 10); LineTo(hdc, cx + 10, cy + 4);
        }
    }
    SelectObject(hdc, old);
    DeleteObject(pen);
}

/// Repaint what the selection covered before and covers now.
unsafe fn dirty(hw: HWND, before: Option<RECT>) {
    let now = sel();
    let r = match (before, now) {
        (Some(a), Some(b)) => RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) },
        (Some(a), None) | (None, Some(a)) => a,
        _ => return,
    };
    InvalidateRect(hw, &RECT { left: r.left - 3, top: r.top - 3, right: r.right + 3, bottom: r.bottom + 3 }, 0);
}

/// Cuts the selected region out of the desktop copy and hands it on.
unsafe fn finish(hw: HWND) {
    let (r, orig) = match (sel(), ST.with_borrow(|s| s.as_ref().map(|s| s.orig))) {
        (Some(r), Some(o)) => (r, o),
        _ => return DestroyWindow_(hw),
    };
    let (rw, rh) = (r.right - r.left, r.bottom - r.top);
    if rw < 3 || rh < 3 {
        return DestroyWindow_(hw); // a click, not a drag
    }
    let scr = GetDC(null_mut());
    let (src, dst) = (CreateCompatibleDC(scr), CreateCompatibleDC(scr));
    let piece = CreateCompatibleBitmap(scr, rw, rh);
    let (o1, o2) = (SelectObject(src, orig), SelectObject(dst, piece));
    BitBlt(dst, 0, 0, rw, rh, src, r.left, r.top, SRCCOPY);
    SelectObject(src, o1);
    SelectObject(dst, o2);
    DeleteDC(src);
    DeleteDC(dst);
    ReleaseDC(null_mut(), scr);
    DestroyWindow_(hw); // the dimmed screen goes first; saving takes a moment
    if let Some(name) = super::save_bitmap(piece) {
        if let Ok(mut d) = DONE.lock() {
            *d = Some(name);
        }
        PostMessageW(super::BAR.load(Relaxed) as HWND, super::SNIP, 2, 0);
    }
}

#[allow(non_snake_case)]
unsafe fn DestroyWindow_(hw: HWND) {
    DestroyWindow(hw);
}

unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let pt = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(tool) = ST.with_borrow(|s| s.as_ref().and_then(|s| tool_at(s.w, pt.0, pt.1))) {
                if tool == Tool::Full {
                    ST.with_borrow_mut(|s| if let Some(s) = s { s.from = Some((0, 0)); s.to = (s.w, s.h); });
                    finish(hw);
                } else {
                    ST.with_borrow_mut(|s| if let Some(s) = s { s.tool = tool; s.from = None; s.path.clear(); });
                    InvalidateRect(hw, null(), 0);
                }
                return 0;
            }
            ST.with_borrow_mut(|s| {
                if let Some(s) = s {
                    s.from = Some(pt);
                    s.to = pt;
                    s.path.clear();
                    s.path.push(pt);
                }
            });
            SetCapture(hw);
            0
        }
        WM_MOUSEMOVE => {
            let toolbar_hover = ST.with_borrow(|s| s.as_ref().and_then(|s| tool_at(s.w, pt.0, pt.1)));
            let hover_changed = ST.with_borrow_mut(|s| s.as_mut().is_some_and(|s| {
                if s.hover != toolbar_hover { s.hover = toolbar_hover; true } else { false }
            }));
            if wp & 1 != 0 && sel().is_some() { // MK_LBUTTON
                let before = sel();
                ST.with_borrow_mut(|s| {
                    if let Some(s) = s {
                        s.to = (pt.0.clamp(0, s.w), pt.1.clamp(0, s.h));
                        if s.tool == Tool::Free { s.path.push(s.to); }
                    }
                });
                dirty(hw, before);
            }
            if hover_changed { InvalidateRect(hw, null(), 0); }
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            // A toolbar button changes the tool but does not start a selection;
            // do not let its mouse-up be interpreted as a zero-sized capture.
            if sel().is_none() { return 0; }
            finish(hw);
            0
        }
        WM_RBUTTONDOWN => {
            DestroyWindow(hw);
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}
