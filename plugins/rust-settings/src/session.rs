//! The portable settings UI only exists while its window is open. Serialize two cold
//! launches, and forward only a page number to a window from this exact package.
use super::*;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

pub(super) const CLASS: &str = "WinRustSettings.Standalone";
pub(super) const NAVIGATE: u32 = WM_APP + 5;

pub(super) struct Startup(HANDLE);

impl Startup {
    pub(super) fn lock() -> Self {
        unsafe {
            let h = CreateMutexW(null(), 0, wide(r"Local\WinRust10.Settings.Startup").as_ptr());
            if !h.is_null() && !matches!(WaitForSingleObject(h, 5000), WAIT_OBJECT_0 | WAIT_ABANDONED) {
                CloseHandle(h);
                return Self(null_mut());
            }
            Self(h)
        }
    }
}

impl Drop for Startup {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ReleaseMutex(self.0); CloseHandle(self.0); }
        }
    }
}

pub(super) fn reuse(page: Option<usize>) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let class = wide(CLASS);
    let mut h = null_mut();
    unsafe {
        loop {
            h = FindWindowExW(null_mut(), h, class.as_ptr(), null());
            if h.is_null() { return false; }
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            if winrust_common::proc::exe_path(pid).is_some_and(|path| path.eq_ignore_ascii_case(&me.to_string_lossy())) {
                AllowSetForegroundWindow(pid);
                return PostMessageW(h, NAVIGATE, page.map_or(0, |i| i + 1), 0) != 0;
            }
        }
    }
}

pub(super) unsafe fn navigate(hwnd: HWND, request: usize) {
    unsafe {
        if IsIconic(hwnd) != 0 { ShowWindow(hwnd, SW_RESTORE); }
        SetForegroundWindow(hwnd);
        // Win+I raises the existing page. Never cancel an input prompt or a display confirmation.
        if let Some(i) = request.checked_sub(1)
            && APP.with_borrow(|a| i < a.pages.len() && i != a.page && a.pending == 0 && a.prompt.is_none() && a.drag.is_none() && a.arr.is_none())
        {
            goto(hwnd, i);
        }
    }
}
