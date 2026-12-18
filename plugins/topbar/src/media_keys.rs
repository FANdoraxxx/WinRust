//! Standalone media transport. Only background workers can start the optional Win10 host.
use std::{cell::Cell, os::windows::io::AsRawHandle, process::Command, sync::atomic::{AtomicU64, Ordering::Relaxed}};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::{SystemInformation::GetTickCount64, Threading::{CreateEventW, WaitForMultipleObjects}},
    UI::Input::KeyboardAndMouse::*,
};

pub(super) fn command(vk: u16) -> Option<u8> {
    match vk {
        VK_MEDIA_PREV_TRACK => Some(0),
        VK_MEDIA_PLAY_PAUSE => Some(1),
        VK_MEDIA_NEXT_TRACK => Some(2),
        VK_MEDIA_STOP => Some(3),
        _ => None,
    }
}

thread_local! { static HELD: Cell<u8> = const { Cell::new(0) }; }
static RETRY_AFTER: AtomicU64 = AtomicU64::new(0);

// Swallow the matching release and repeats only if the first press was posted.
// Otherwise leave the foreground app's native media handling intact.
pub(super) fn dispatch(cmd: u8, down: bool, post: impl FnOnce() -> bool) -> bool {
    let bit = 1 << cmd;
    let held = HELD.get();
    if held & bit != 0 {
        if !down { HELD.set(held & !bit); }
        return true;
    }
    if !down || cooling_down() || !post() { return false; }
    HELD.set(held | bit);
    true
}

fn cooling_down() -> bool {
    RETRY_AFTER.load(Relaxed) > unsafe { GetTickCount64() }
}

// Serialized by the manager cache. No polling timer or additional resident worker.
pub(super) fn recover() -> bool {
    if !winrust_common::settings::standalone() || cooling_down() { return false; }
    let ready = start_host();
    if !ready { RETRY_AFTER.store(unsafe { GetTickCount64() } + 30_000, Relaxed); }
    ready
}

fn start_host() -> bool {
    let Ok(bar) = std::env::current_exe() else { return false };
    let pid = std::process::id().to_string();
    let name: Vec<u16> = format!(r"Local\WinRust.MediaReady.{pid}").encode_utf16().chain([0]).collect();
    unsafe {
        let event = CreateEventW(std::ptr::null(), 1, 0, name.as_ptr());
        if event.is_null() { return false; }
        let child = Command::new(bar.with_file_name("WinRustMedia.exe")).args(["--owner", &pid]).spawn();
        let ready = child.is_ok_and(|child| {
            let handles = [event, child.as_raw_handle()];
            WaitForMultipleObjects(2, handles.as_ptr(), 0, 4500) == WAIT_OBJECT_0
        });
        CloseHandle(event);
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_only_once_per_press() {
        for (i, vk) in [VK_MEDIA_PREV_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_NEXT_TRACK, VK_MEDIA_STOP].into_iter().enumerate() {
            let cmd = command(vk).unwrap();
            assert_eq!(cmd, i as u8);
            assert!(!dispatch(cmd, true, || false));
            assert!(!dispatch(cmd, false, || panic!()));
            for _ in 0..2 {
                assert!(dispatch(cmd, true, || true));
                assert!(dispatch(cmd, true, || panic!("repeat")));
                assert!(dispatch(cmd, false, || panic!("release")));
            }
        }
        assert_eq!(command(VK_VOLUME_UP), None);
        assert_eq!(command(VK_VOLUME_MUTE), None);
    }
}
