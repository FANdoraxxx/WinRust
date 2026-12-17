//! Current-session shell only. Controller requests a normal Explorer exit first.
//! Never runs logon items, changes Winlogon, or terminates a process by name.
use super::*;
use std::{os::windows::io::AsRawHandle, process::Child};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, WaitForMultipleObjects, WaitForSingleObject, INFINITE},
};

fn launch(desktop: bool) -> std::io::Result<Child> {
    let mut cmd = quiet(dir().join(if desktop { "rust-explorer.exe" } else { "topbar.exe" }));
    if desktop { cmd.arg("--desktop"); }
    cmd.arg("--win10-session").env("WINRUST_STYLE", "win10").creation_flags(NO_WINDOW).spawn()
}

fn stop(child: &mut Child, desktop: bool) {
    if let Ok(Some(_)) = child.try_wait() { return; }
    let (class, title, message) = if desktop { ("Progman", "rs-desktop", WM_APP + 0x310) } else { ("topbar", "topbar", WM_CLOSE) };
    unsafe {
        let h = FindWindowW(wide(class).as_ptr(), wide(title).as_ptr());
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == child.id() { PostMessageW(h, message, 0, 0); }
        if WaitForSingleObject(child.as_raw_handle(), 1700) != WAIT_OBJECT_0 {
            let _ = child.kill(); // own child handle only, never another file manager
            let _ = child.wait();
        }
    }
}

fn monitor(stop_event: HANDLE, bar: &mut Child, desk: &mut Child) -> bool {
    let (mut since, mut restarts) = (Instant::now(), 0);
    loop {
        let handles = [stop_event, bar.as_raw_handle(), desk.as_raw_handle()];
        let result = unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };
        if result == WAIT_OBJECT_0 { return true; }
        if !(1..=2).contains(&result) { return false; }
        if since.elapsed() > Duration::from_secs(120) { since = Instant::now(); restarts = 0; }
        if restarts >= 3 { return false; }
        restarts += 1;
        let desktop = result == 2;
        log(if desktop { "session: restarting desktop" } else { "session: restarting bar" });
        let Ok(next) = launch(desktop) else { return false };
        if desktop { *desk = next; } else { *bar = next; }
    }
}

pub(super) fn run() -> i32 {
    if winrust_common::proc::elevated() || unsafe { !GetShellWindow().is_null() } || bar_up() {
        return 12;
    }
    let stop_event = unsafe {
        let h = CreateEventW(ptr::null(), 1, 0, wide(winrust_common::settings::SESSION_STOP).as_ptr());
        if h.is_null() || GetLastError() == ERROR_ALREADY_EXISTS { return 13; }
        windows_sys::Win32::System::Console::FreeConsole();
        h
    };
    log("session: independent, no startup replay");
    let mut clean = false;
    if let Ok(mut bar) = launch(false) {
        if let Ok(mut desk) = launch(true) {
            clean = monitor(stop_event, &mut bar, &mut desk);
            stop(&mut bar, false);
            stop(&mut desk, true);
        } else {
            stop(&mut bar, false);
        }
    }
    unsafe { CloseHandle(stop_event); }
    // Restore the native shell only on an explicit stop or failed recovery.
    if unsafe { GetShellWindow().is_null() } && let Some(root) = std::env::var_os("SystemRoot") {
        let _ = quiet(PathBuf::from(root).join("explorer.exe")).spawn();
    }
    log(if clean { "session: stopped" } else { "session: failed; requested Explorer" });
    if clean { 0 } else { 14 }
}
