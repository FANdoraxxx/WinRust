//! Optional per-display sources for generators that can't publish through Explorer.
//! Local machine config only. Decode on a worker and swap the whole frame atomically.
use super::{virt, wall};
use std::{cell::RefCell, fs, path::PathBuf, ptr, sync::mpsc, time::SystemTime};
use windows_sys::Win32::{Foundation::*, Graphics::{Gdi::*, GdiPlus::*}, UI::WindowsAndMessaging::*};

pub const READY: u32 = WM_APP + 0x311;

#[derive(Clone, Debug, PartialEq)]
struct Source {
    path: PathBuf,
    time: SystemTime,
    len: u64,
    rect: [i32; 4],
}

#[derive(Clone, Debug, PartialEq)]
struct Frame {
    width: i32,
    height: i32,
    sources: Vec<Source>,
    color: u32,
    position: i32,
}

struct Bitmap(isize);
impl Drop for Bitmap {
    fn drop(&mut self) {
        if self.0 != 0 { unsafe { DeleteObject(self.0 as _); } }
    }
}

#[derive(Default)]
struct State {
    applied: Option<Frame>,
    pending: Option<(Frame, mpsc::Receiver<Option<Bitmap>>)>,
}
thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }

fn lookup(config: &str, device: &str) -> Option<PathBuf> {
    config.trim_start_matches('\u{feff}').lines().filter_map(|l| l.split_once('|')).find_map(|(name, path)| {
        let p = PathBuf::from(path.trim());
        (device.eq_ignore_ascii_case(name.trim()) && p.is_absolute()
            && matches!(p.components().next(), Some(std::path::Component::Prefix(s)) if matches!(s.kind(), std::path::Prefix::Disk(_)))).then_some(p)
    })
}

pub fn local(p: &std::path::Path) -> bool {
    p.is_absolute() && matches!(p.components().next(), Some(std::path::Component::Prefix(s)) if matches!(s.kind(), std::path::Prefix::Disk(_)))
}

fn current(config: &str) -> Option<Frame> {
    let (vx, vy, width, height) = virt();
    let api = super::wall_service::snapshot();
    let mut sources = Vec::new();
    let fallback = winrust_common::wallpaper::stamp().0;
    let color = api.as_ref().map_or(0, |s| s.color);
    let position = api.as_ref().map_or(4, |s| s.position);
    if api.as_ref().is_some_and(|s| !s.enabled) { return Some(Frame { width, height, sources, color, position }); }
    for m in super::wall_service::monitors() {
        let path = api.as_ref().and_then(|s| s.files.get(&m.id).cloned())
            .or_else(|| lookup(config, &m.device)).or_else(|| api.as_ref().and(fallback.clone()))?;
        if path.as_os_str().is_empty() { continue; }
        let meta = fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() == 0 { return None; }
        let r = m.rect;
        let rect = if position == 5 { [0, 0, width, height] } else { [r.left - vx, r.top - vy, r.right - r.left, r.bottom - r.top] };
        sources.push(Source { path, time: meta.modified().ok()?, len: meta.len(), rect });
        if position == 5 { break; }
    }
    Some(Frame { width, height, sources, color, position })
}

fn config() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("rs-shell").join("wallpapers.txt"))
}

fn read_frame() -> Option<Frame> {
    if super::wall_service::snapshot().is_some() { return current(""); }
    let path = config()?;
    if fs::metadata(&path).ok()?.len() > 65536 { return None; }
    current(&fs::read_to_string(path).ok()?)
}

unsafe fn draw(g: *mut GpGraphics, src: &Source, position: i32) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<_> = src.path.as_os_str().encode_wide().chain([0]).collect();
    let mut img = ptr::null_mut();
    unsafe {
        if GdipLoadImageFromFile(path.as_ptr(), &mut img) != 0 { return false; }
        let (mut w, mut h) = (0, 0);
        let [x, y, mw, mh] = src.rect;
        let ok = GdipGetImageWidth(img, &mut w) == 0 && GdipGetImageHeight(img, &mut h) == 0
            && (1..=65535).contains(&w) && (1..=65535).contains(&h) && {
                let (w, h) = (w as i32, h as i32);
            let blit = |[dx, dy, dw, dh]: [i32; 4], [sx, sy, sw, sh]: [i32; 4]| {
                GdipDrawImageRectRectI(g, img, dx, dy, dw, dh, sx, sy, sw, sh, UnitPixel, ptr::null(), 0, ptr::null_mut()) == 0
            };
            match position {
                0 => {
                    let (dw, dh) = (mw.min(w), mh.min(h));
                    blit([x+(mw-dw)/2,y+(mh-dh)/2,dw,dh], [(w-dw)/2,(h-dh)/2,dw,dh])
                }
                1 => {
                    let mut brush = ptr::null_mut();
                    GdipCreateTexture(img, WrapModeTile, &mut brush) == 0 && {
                        GdipTranslateTextureTransform(brush, x as _, y as _, MatrixOrderAppend);
                        let ok = GdipFillRectangleI(g, brush.cast(), x, y, mw, mh) == 0;
                        GdipDeleteBrush(brush.cast());
                        ok
                    }
                }
                2 => blit(src.rect, [0,0,w,h]),
                3 => {
                    let scale = (mw as f64 / w as f64).min(mh as f64 / h as f64);
                    let (dw, dh) = ((w as f64 * scale).round() as i32, (h as f64 * scale).round() as i32);
                    blit([x+(mw-dw)/2,y+(mh-dh)/2,dw,dh], [0,0,w,h])
                }
                _ => {
                    let (sx, sy, sw, sh) = wall::fill_src(w,h,mw,mh);
                    blit(src.rect, [sx,sy,sw,sh])
                }
            }
            };
        GdipDisposeImage(img);
        ok
    }
}

fn render(frame: &Frame) -> Option<Bitmap> {
    unsafe {
        let screen = GetDC(ptr::null_mut());
        if screen.is_null() { return None; }
        let bmp = CreateCompatibleBitmap(screen, frame.width, frame.height);
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(ptr::null_mut(), screen);
        let result = Bitmap(bmp as isize);
        if dc.is_null() { return None; }
        if bmp.is_null() { DeleteDC(dc); return None; }
        let old = SelectObject(dc, bmp);
        let mut g = ptr::null_mut();
        let ok = !old.is_null() && GdipCreateFromHDC(dc, &mut g) == 0 && {
            let c = frame.color;
            GdipGraphicsClear(g, 0xff000000 | ((c & 255) << 16) | (c & 0xff00) | (c >> 16));
            GdipSetInterpolationMode(g, InterpolationModeBilinear);
            let complete = frame.sources.iter().all(|s| draw(g, s, frame.position));
            GdipDeleteGraphics(g);
            complete
        };
        SelectObject(dc, old);
        DeleteDC(dc);
        GdiFlush();
        ok.then_some(result)
    }
}

pub fn reset() { STATE.set(State::default()); }

/// Reuse the existing desktop change timer. Nothing is allocated for image data while idle.
pub fn follow(h: HWND) -> bool {
    let Some(frame) = read_frame() else {
        // A producer may replace a file in two steps. Keep the last good frame during the gap.
        if (super::wall_service::snapshot().is_some() || config().is_some_and(|p| p.is_file())) && STATE.with_borrow(|s| s.applied.is_some()) { return true; }
        if STATE.with_borrow(|s| s.applied.is_some()) {
            super::places::WALL_STAMP.set(Some((None, None)));
        }
        reset();
        return false;
    };
    if STATE.with_borrow(|s| s.applied.as_ref() == Some(&frame) || s.pending.is_some()) { return true; }
    let (tx, rx) = mpsc::channel();
    STATE.with_borrow_mut(|s| s.pending = Some((frame.clone(), rx)));
    let hwnd = h as isize;
    if std::thread::Builder::new().spawn(move || {
        if tx.send(render(&frame)).is_ok() { unsafe { PostMessageW(hwnd as _, READY, 0, 0); } }
    }).is_err() { STATE.with_borrow_mut(|s| s.pending = None); }
    true
}

pub fn finish(h: HWND) {
    let pair = STATE.with_borrow_mut(|s| {
        let (_, rx) = s.pending.as_ref()?;
        let result = match rx.try_recv() {
            Result::Ok(bitmap) => bitmap,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(_) => None,
        };
        let (frame, _) = s.pending.take()?;
        Some((frame, result?))
    });
    let Some((frame, mut bitmap)) = pair else { return };
    if read_frame().as_ref() != Some(&frame) { return; }
    let old = super::WALL.replace((std::mem::take(&mut bitmap.0), frame.width, frame.height)).0;
    drop(Bitmap(old));
    STATE.with_borrow_mut(|s| s.applied = Some(frame));
    super::places::repaint_wall(h);
}

#[test]
fn config_is_device_based_and_local_only() {
    let s = "\u{feff}B|C:\\资料\\b.png\r\nA|D:\\a.png\nC|\\\\remote\\share\\file\nD|relative.png";
    assert_eq!(lookup(s, "a").unwrap(), PathBuf::from(r"D:\a.png"));
    assert_eq!(lookup(s, "B").unwrap(), PathBuf::from(r"C:\资料\b.png"));
    for id in ["C", "D", "missing"] { assert!(lookup(s, id).is_none()); }
}

#[test]
#[ignore = "requires a configured local wallpaper and an interactive session"]
fn render_live_sources_without_changing_the_desktop() {
    super::ui::gdiplus_start();
    let frame = read_frame().expect("per-display config");
    assert!(render(&frame).is_some());
    assert_eq!(Some(&frame), read_frame().as_ref());
    eprintln!("rendered {} monitors, {}x{}", frame.sources.len(), frame.width, frame.height);
}
