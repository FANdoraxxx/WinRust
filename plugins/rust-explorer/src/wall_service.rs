//! Standalone desktop only: serve the public static wallpaper API in this STA.
//! No registry writes or persistence. The OS proxy marshals calls to our UI thread.
use std::{cell::RefCell, collections::HashMap, ffi::c_void, path::PathBuf, ptr};
use windows::{
    core::{implement, Interface, IUnknown, Ref, Result, GUID, PCWSTR, PWSTR, BOOL},
    Win32::{Foundation::*, System::Com::*, UI::Shell::*},
};
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::SetTimer};

pub const REDRAW: usize = 0x5701;

pub(crate) struct Monitor {
    pub id: String,
    pub device: String,
    pub rect: RECT,
}

fn name(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
}

pub(crate) fn monitors() -> Vec<Monitor> {
    let (vx, vy, ..) = super::virt();
    super::wall::monitors(vx, vy).iter().filter_map(|r| unsafe {
        let rect = RECT { left: vx + r.left, top: vy + r.top, right: vx + r.right, bottom: vy + r.bottom };
        let point = windows_sys::Win32::Foundation::POINT { x: rect.left, y: rect.top };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as _;
        if GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONULL), &mut info.monitorInfo) == 0 { return None; }
        let device = name(&info.szDevice);
        let mut display = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as _, ..Default::default() };
        let mut index = 0;
        let mut id = device.clone();
        // EDD_GET_DEVICE_INTERFACE_NAME returns the same monitor interface path as the shell.
        while EnumDisplayDevicesW(info.szDevice.as_ptr(), index, &mut display, 1) != 0 {
            if display.StateFlags & DISPLAY_DEVICE_ACTIVE != 0 && display.DeviceID[0] != 0 {
                id = name(&display.DeviceID);
                break;
            }
            index += 1;
        }
        Some(Monitor { id, device, rect })
    }).collect()
}

#[derive(Clone)]
pub(crate) struct Settings {
    pub files: HashMap<String, PathBuf>,
    pub position: i32,
    pub color: u32,
    pub enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { files: HashMap::new(), position: DWPOS_FILL.0, color: unsafe { GetSysColor(COLOR_BACKGROUND) }, enabled: true }
    }
}

thread_local! {
    static SETTINGS: RefCell<Option<Settings>> = const { RefCell::new(None) };
}

pub(crate) fn snapshot() -> Option<Settings> { SETTINGS.with_borrow(Clone::clone) }

fn task_string(s: &str) -> Result<PWSTR> {
    let data: Vec<_> = s.encode_utf16().chain([0]).collect();
    unsafe {
        let p = CoTaskMemAlloc(data.len() * 2).cast::<u16>();
        if p.is_null() { return Err(E_OUTOFMEMORY.into()); }
        ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        Ok(PWSTR(p))
    }
}

fn target(id: &PCWSTR) -> Result<Monitor> {
    if id.is_null() { return Err(E_INVALIDARG.into()); }
    let key = unsafe { id.to_string() }.map_err(|_| E_INVALIDARG)?;
    monitors().into_iter().find(|m| m.id.eq_ignore_ascii_case(&key) || m.device.eq_ignore_ascii_case(&key)).ok_or_else(|| E_INVALIDARG.into())
}

#[implement(IDesktopWallpaper)]
struct Wallpaper { window: isize }

impl Wallpaper {
    fn update(&self, edit: impl FnOnce(&mut Settings)) -> Result<()> {
        if self.window == 0 { return Err(E_NOTIMPL.into()); }
        SETTINGS.with_borrow_mut(|s| edit(s.get_or_insert_with(Settings::default)));
        // Applications typically set one file per screen and then the position.
        unsafe { SetTimer(self.window as _, REDRAW, 120, None); }
        Ok(())
    }
}

impl IDesktopWallpaper_Impl for Wallpaper_Impl {
    fn GetMonitorDevicePathCount(&self) -> Result<u32> { Ok(monitors().len() as u32) }
    fn GetMonitorDevicePathAt(&self, index: u32) -> Result<PWSTR> {
        task_string(&monitors().get(index as usize).ok_or(E_INVALIDARG)?.id)
    }
    fn GetMonitorRECT(&self, id: &PCWSTR) -> Result<RECT> { Ok(target(id)?.rect) }

    fn SetWallpaper(&self, id: &PCWSTR, path: &PCWSTR) -> Result<()> {
        if path.is_null() { return Err(E_INVALIDARG.into()); }
        let path = PathBuf::from(unsafe { path.to_string() }.map_err(|_| E_INVALIDARG)?);
        if !path.as_os_str().is_empty() {
            if !super::display_wall::local(&path) { return Err(E_INVALIDARG.into()); }
            if !path.is_file() { return Err(windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0).into()); }
        }
        let screens = if id.is_null() { monitors() } else { vec![target(id)?] };
        if screens.is_empty() { return Err(E_INVALIDARG.into()); }
        self.update(|s| {
            for m in screens { s.files.insert(m.id, path.clone()); }
            s.enabled = true;
        })
    }
    fn GetWallpaper(&self, id: &PCWSTR) -> Result<PWSTR> {
        let screens = if id.is_null() { monitors() } else { vec![target(id)?] };
        let s = snapshot().unwrap_or_default();
        let fallback = winrust_common::wallpaper::stamp().0.unwrap_or_default();
        let mut paths = screens.iter().map(|m| s.files.get(&m.id).unwrap_or(&fallback));
        let first = paths.next().ok_or(E_INVALIDARG)?;
        task_string(if paths.all(|p| p == first) { first.to_str().unwrap_or("") } else { "" })
    }
    fn SetPosition(&self, p: DESKTOP_WALLPAPER_POSITION) -> Result<()> {
        if !(DWPOS_CENTER.0..=DWPOS_SPAN.0).contains(&p.0) { return Err(E_INVALIDARG.into()); }
        self.update(|s| s.position = p.0)
    }
    fn GetPosition(&self) -> Result<DESKTOP_WALLPAPER_POSITION> {
        Ok(DESKTOP_WALLPAPER_POSITION(snapshot().unwrap_or_default().position))
    }
    fn SetBackgroundColor(&self, c: COLORREF) -> Result<()> { self.update(|s| s.color = c.0 & 0xffffff) }
    fn GetBackgroundColor(&self) -> Result<COLORREF> { Ok(COLORREF(snapshot().unwrap_or_default().color)) }
    fn Enable(&self, enable: BOOL) -> Result<()> { self.update(|s| s.enabled = enable.as_bool()) }
    fn GetStatus(&self) -> Result<DESKTOP_SLIDESHOW_STATE> { Ok(DESKTOP_SLIDESHOW_STATE(0)) }
    fn SetSlideshow(&self, _: Ref<IShellItemArray>) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn GetSlideshow(&self) -> Result<IShellItemArray> { Err(E_NOTIMPL.into()) }
    fn SetSlideshowOptions(&self, _: DESKTOP_SLIDESHOW_OPTIONS, _: u32) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn GetSlideshowOptions(&self, _: *mut DESKTOP_SLIDESHOW_OPTIONS, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn AdvanceSlideshow(&self, _: &PCWSTR, _: DESKTOP_SLIDESHOW_DIRECTION) -> Result<()> { Err(E_NOTIMPL.into()) }
}

#[implement(IClassFactory)]
struct Factory { window: isize }

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if out.is_null() || iid.is_null() { return Err(E_POINTER.into()); }
        unsafe { *out = ptr::null_mut(); }
        if !outer.is_null() { return Err(CLASS_E_NOAGGREGATION.into()); }
        let instance: IDesktopWallpaper = Wallpaper { window: self.window }.into();
        unsafe { instance.query(iid, out).ok() }
    }
    fn LockServer(&self, _: BOOL) -> Result<()> { Ok(()) }
}

pub struct Registration(u32);
impl Drop for Registration {
    fn drop(&mut self) { unsafe { let _ = CoRevokeClassObject(self.0); } }
}

pub fn register(window: isize) -> Result<Option<Registration>> {
    unsafe {
        match CoGetClassObject::<IClassFactory>(&DesktopWallpaper, CLSCTX_LOCAL_SERVER, None) {
            Ok(_) => return Ok(None),
            Err(e) if e.code() == REGDB_E_CLASSNOTREG => (),
            Err(e) => return Err(e),
        }
        let factory: IClassFactory = Factory { window }.into();
        let cookie = CoRegisterClassObject(&DesktopWallpaper, &factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)?;
        Ok(Some(Registration(cookie)))
    }
}

#[test]
fn independent_objects_share_per_screen_state_without_changing_windows() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let pictures = monitors();
    if pictures.is_empty() { return; }
    let path = std::env::current_exe().unwrap();
    let value = super::w(&path.to_string_lossy());
    unsafe {
        let h = CreateWindowExW(0, super::w("STATIC").as_ptr(), ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, ptr::null_mut(), ptr::null_mut(), ptr::null());
        assert!(!h.is_null());
        let a: IDesktopWallpaper = Wallpaper { window: h as isize }.into();
        let b: IDesktopWallpaper = Wallpaper { window: h as isize }.into();
        let id = a.GetMonitorDevicePathAt(0).unwrap();
        assert!(a.GetMonitorDevicePathAt(pictures.len() as u32).is_err());
        assert!(a.SetWallpaper(id, PCWSTR(super::w(r"\\remote\share\a.png").as_ptr())).is_err());
        a.SetWallpaper(id, PCWSTR(value.as_ptr())).unwrap();
        let file = b.GetWallpaper(id).unwrap();
        assert_eq!(file.to_string().unwrap(), path.to_string_lossy());
        CoTaskMemFree(Some(file.0.cast()));
        CoTaskMemFree(Some(id.0.cast()));
        for p in [DWPOS_CENTER, DWPOS_TILE, DWPOS_STRETCH, DWPOS_FIT, DWPOS_FILL, DWPOS_SPAN] {
            b.SetPosition(p).unwrap();
            assert_eq!(a.GetPosition().unwrap(), p);
        }
        assert!(a.SetPosition(DESKTOP_WALLPAPER_POSITION(99)).is_err());
        a.SetBackgroundColor(COLORREF(0xabcdef)).unwrap();
        assert_eq!(b.GetBackgroundColor().unwrap().0, 0xabcdef);
        KillTimer(h, REDRAW);
        DestroyWindow(h);
        SETTINGS.set(None);
    }
}

#[test]
#[ignore = "run alone on a standalone desktop with no wallpaper service"]
fn remote_wallpaper_client() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use std::{process::Command, time::{Duration, Instant}};
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        if std::env::var_os("WR_TEST_COM_CLIENT").is_some() {
            let api: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_LOCAL_SERVER).unwrap();
            let count = api.GetMonitorDevicePathCount().unwrap();
            assert!(count > 0);
            for i in 0..count {
                let id = api.GetMonitorDevicePathAt(i).unwrap();
                let rect = api.GetMonitorRECT(id).unwrap();
                assert!(rect.right > rect.left && rect.bottom > rect.top);
                eprintln!("monitor {i}: {}x{}", rect.right - rect.left, rect.bottom - rect.top);
                let path = api.GetWallpaper(id).unwrap();
                CoTaskMemFree(Some(path.0.cast()));
                CoTaskMemFree(Some(id.0.cast()));
            }
            return;
        }
        let guard = register(0).unwrap().expect("already registered");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["remote_wallpaper_client", "--ignored", "--nocapture"]).env("WR_TEST_COM_CLIENT", "1").spawn().unwrap();
        let start = Instant::now();
        let status = loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 { DispatchMessageW(&msg); }
            if let Some(status) = child.try_wait().unwrap() { break status; }
            if start.elapsed() > Duration::from_secs(6) { let _ = child.kill(); panic!("COM timeout"); }
            std::thread::sleep(Duration::from_millis(2));
        };
        drop(guard);
        assert!(status.success());
    }
}
