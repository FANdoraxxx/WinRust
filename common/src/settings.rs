//! The portable Win10 session uses its bundled rust-settings and never lends the desktop to Explorer.
//! In an installed session Windows Settings is a Store app: it opens only while Explorer is the shell (activation
//! fails with 0x80040900 otherwise, also with a shell window of our own registered). So with rust-explorer in place of Explorer:
//! start Explorer for as long as Settings is open, then end it again, which keeps the RAM saving. Done on a background thread:
//! it waits for processes, a hook or UI thread must not. Shared by Win+I (reshell) and the topbar's menus.
use crate::proc;
use std::{os::windows::process::CommandExt, process::{Command, Stdio}, thread::sleep, time::Duration};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::{
        Input::KeyboardAndMouse::keybd_event,
        WindowsAndMessaging::{EnumChildWindows, EnumWindows, FindWindowExW, GA_ROOT, GetAncestor, GetClassNameW, GetDesktopWindow, GetShellWindow, GetWindow, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow},
    },
};

const SETTINGS: &str = "SystemSettings.exe";
pub const SESSION_STOP: &str = r"Local\WinRust10.Standalone.Stop";

/// Set on the session desktop, bar and their on-demand Settings window.
pub fn standalone() -> bool {
    static ACTIVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| std::env::args().any(|arg| arg == "--win10-session"))
}
const ENROLL: &str = "CredentialEnrollmentManager.exe"; // the PIN / Windows Hello setup dialog

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn pid_of(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, &mut p) };
    p
}

fn shell_pid() -> Option<u32> {
    let h = unsafe { GetShellWindow() };
    (!h.is_null()).then(|| pid_of(h))
}

pub fn explorer_shell() -> bool {
    shell_pid().is_some_and(|p| proc::list().iter().any(|(i, n)| *i == p && n.eq_ignore_ascii_case("explorer.exe")))
}

/// The shell's own taskbar comes last (the topbar has a Shell_TrayWnd of its own, so only one that belongs to the shell process counts).
fn explorer_tray() -> bool {
    let Some(sp) = shell_pid() else { return false };
    let cls = w("Shell_TrayWnd");
    let mut t = std::ptr::null_mut();
    loop {
        t = unsafe { FindWindowExW(std::ptr::null_mut(), t, cls.as_ptr(), std::ptr::null()) };
        if t.is_null() {
            return false;
        }
        if pid_of(t) == sp {
            return true;
        }
    }
}

/// A Settings process's CoreWindow and the top-level frame that shows it. Older builds make the CoreWindow a top-level
/// window owned by the ApplicationFrameWindow; newer ones (26300) make it a child of that frame, so a search of the
/// top-level windows found nothing: Settings opened behind the other windows and the next Win+I ended it as "not showing".
fn settings_window(pid: u32) -> Option<(HWND, HWND)> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> i32 {
        let d = unsafe { &mut *(l as *mut (u32, HWND)) };
        if pid_of(h) != d.0 {
            return 1;
        }
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) } as usize;
        if String::from_utf16_lossy(&buf[..n]) == "Windows.UI.Core.CoreWindow" {
            d.1 = h;
            return 0;
        }
        1
    }
    let mut d: (u32, HWND) = (pid, std::ptr::null_mut());
    // from the desktop window down: every top-level window and, recursively, their children
    unsafe { EnumChildWindows(GetDesktopWindow(), Some(cb), &mut d as *mut _ as LPARAM) };
    let core = d.1;
    if core.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(core, GA_ROOT) };
    let frame = if !root.is_null() && root != core {
        root // newer builds: the frame is the CoreWindow's parent
    } else {
        let o = unsafe { GetWindow(core, 4) }; // GW_OWNER: the frame on older builds
        if o.is_null() { core } else { o }
    };
    Some((core, frame))
}

/// A fullscreen game keeps the screen: Settings opens behind it unless it is brought to the front.
fn raise() {
    let Some((_, frame)) = proc::pids(SETTINGS).into_iter().find_map(settings_window) else { return };
    unsafe {
        keybd_event(0x12, 0, 0, 0); // an Alt tap lets SetForegroundWindow through
        keybd_event(0x12, 0, 2, 0);
        if IsIconic(frame) != 0 {
            ShowWindow(frame, 9); // SW_RESTORE, only when minimized: a maximized window stays maximized
        }
        SetForegroundWindow(frame);
    }
}

unsafe extern "system" fn hung_cb(h: HWND, l: LPARAM) -> i32 {
    let d = unsafe { &mut *(l as *mut (u32, bool)) };
    if pid_of(h) == d.0 && unsafe { IsWindowVisible(h) != 0 && IsHungAppWindow(h) != 0 } {
        d.1 = true;
    }
    1
}

fn hung(pid: u32) -> bool {
    let mut d = (pid, false);
    unsafe { EnumWindows(Some(hung_cb), &mut d as *mut _ as LPARAM) };
    d.1
}

/// A window the user can see: visible and not cloaked by the shell (a minimized frame counts too).
fn seen(h: HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut cloaked = 0u32;
    unsafe { IsWindowVisible(h) != 0 && (IsIconic(h) != 0 || DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as _, 4) != 0 || cloaked == 0) }
}

/// Whether a Settings process shows a window. A child CoreWindow is judged by its frame only: the cloak is on the frame,
/// and asking a child window for it fails, which `seen` would take as "not cloaked".
fn showing(pid: u32) -> bool {
    settings_window(pid).is_some_and(|(core, frame)| if frame == core { seen(core) } else { seen(frame) || (unsafe { GetAncestor(core, GA_ROOT) } == core && seen(core)) })
}

/// A Settings process that is no use: hung (opened before the shell was ready), or closed but kept alive suspended with
/// its window cloaked. Either swallows every later launch, so the page never shows, and a closed one never exits, so the
/// Explorer started for it was never ended.
fn stale(pid: u32) -> bool {
    hung(pid) || !showing(pid)
}

fn any_hung() -> bool {
    proc::pids(SETTINGS).into_iter().any(hung)
}

/// Before a launch: every Settings process that does not show a window. After it: only hung ones (a fresh one has no window yet).
fn kill_stale() {
    proc::pids(SETTINGS).into_iter().filter(|&p| stale(p)).for_each(proc::kill);
}

fn kill_hung() {
    proc::pids(SETTINGS).into_iter().filter(|&p| hung(p)).for_each(proc::kill);
}

fn wait(n: u32, mut done: impl FnMut() -> bool) {
    for _ in 0..n {
        if done() {
            return;
        }
        sleep(Duration::from_millis(100));
    }
}

/// Marks this session's autostart as done, the way Explorer did itself on older builds: an Explorer started as the shell
/// runs the Run keys and the Startup folder again otherwise (a second Chrome window each time Settings opened). The keys
/// are volatile: they go with the session.
pub fn mark_autostart_done() {
    use windows_sys::Win32::System::{Registry::*, RemoteDesktop::ProcessIdToSessionId};
    let mut sid = 0u32;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut sid) };
    for name in ["RunStuffHasBeenRun", "StartupHasBeenRun"] {
        let key = w(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}\{name}"));
        let mut h: HKEY = std::ptr::null_mut();
        if unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, std::ptr::null(), REG_OPTION_VOLATILE, KEY_WRITE, std::ptr::null(), &mut h, std::ptr::null_mut()) } == 0 {
            unsafe { RegCloseKey(h) };
        }
    }
}

/// After WinRust's shell parts are gone: makes sure Explorer is the shell with its taskbar. An explorer.exe started while
/// our desktop (a Progman window) was up stays a plain folder host, and the user was left with no taskbar (#324).
pub fn ensure_explorer_shell() {
    let up = || explorer_shell() && explorer_tray();
    wait(30, up);
    if up() {
        return;
    }
    proc::kill_shell_explorers();
    mark_autostart_done();
    let _ = proc::start_shell_explorer();
    wait(200, up);
}

/// Whether Windows starts Explorer as this user's shell (HKCU Winlogon\Shell overrides HKLM; rs-shell's user mode sets it).
fn explorer_is_configured_shell() -> bool {
    const WL: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
    let shell = crate::reg::get_text(&format!(r"HKCU\{WL}"), "Shell").or_else(|| crate::reg::get_text(&format!(r"HKLM\{WL}"), "Shell"));
    shell.is_none_or(|s| s.trim().is_empty() || s.to_ascii_lowercase().trim_matches('"').ends_with("explorer.exe"))
}

/// At sign-in Explorer and WinRust start together, and Explorer becomes the shell only if no other desktop (Progman) or
/// taskbar (Shell_TrayWnd) is there yet: with the bar or the rust-explorer desktop up first, the session had no shell
/// Explorer at all, and so no Settings (Win+I did nothing or left the desktop black). While Explorer is meant to stay the
/// shell (ReplaceExplorer off), our windows wait for it. Returns at once in every other case, gives up when no explorer.exe
/// has appeared within 10 s (it is not coming) and after `max` in any case. True when Explorer is the shell.
pub fn wait_for_explorer(max: Duration) -> bool {
    if standalone() { return false; }
    let up = || explorer_shell() && explorer_tray();
    if up() || crate::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1) || !explorer_is_configured_shell() {
        return up();
    }
    let t = std::time::Instant::now();
    while !up() {
        let e = t.elapsed();
        if e >= max || (e >= Duration::from_secs(10) && proc::pids("explorer.exe").is_empty()) {
            return false;
        }
        sleep(Duration::from_millis(250));
    }
    true
}

fn has_desktop(p: u32) -> bool {
    proc::cmdline(p).is_some_and(|c| c.contains("--desktop"))
}

const LENT: &str = "Local\\WinRust-ExplorerLent";

/// True while a Settings page holds Explorer as the shell (rs-shell must not raise our desktop then: a desktop raised under it
/// leaves Settings cloaked, and Explorer stays forever waiting for a window that never shows). A named object, set before our
/// desktop is ended, so there is no moment where the desktop is gone and Explorer not yet visible as the shell.
pub fn explorer_lent() -> bool {
    use windows_sys::Win32::{Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError}, System::Threading::OpenMutexW};
    let h = unsafe { OpenMutexW(0x0010_0000 /* SYNCHRONIZE */, 0, w(LENT).as_ptr()) };
    if h.is_null() {
        return unsafe { GetLastError() } == ERROR_ACCESS_DENIED; // made by the elevated bar: exists, just not ours to open
    }
    unsafe { CloseHandle(h) };
    true
}

/// Keep the original AppsFolder identity for icons and existing pins, but not for activation.
pub const SETTINGS_APP: &str = r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

pub fn is_settings_app(id: &str) -> bool {
    id.eq_ignore_ascii_case(SETTINGS_APP) || id.eq_ignore_ascii_case(&SETTINGS_APP[r"shell:AppsFolder\".len()..])
}

/// Only pass known page names, never a user-supplied argument or a helper switch.
fn session_page(uri: &str) -> Option<&'static str> {
    match uri.trim().to_ascii_lowercase().as_str() {
        "ms-settings:" => Some("home"),
        "ms-settings:network" | "ms-settings:network-ethernet" => Some("network"),
        "ms-settings:personalization-background" => Some("personalization"),
        "ms-settings:apps-volume" => Some("sound"),
        _ => own_page(uri),
    }
}

fn session_settings(uri: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING};
    let message = if let Some(page) = session_page(uri) {
        if !proc::elevated() && let Ok(mut exe) = std::env::current_exe() {
            exe.set_file_name("rust-settings.exe");
            if exe.is_file() && Command::new(exe).args([page, "--win10-session"]).stdin(Stdio::null()).creation_flags(0x0800_0000).spawn().is_ok() {
                return;
            }
        }
        crate::t!("Не удалось открыть rust-settings.exe.", "Cannot start rust-settings.exe. Check the standalone package and run without administrator rights.", zh: "无法启动内置设置。请检查独立版目录中的 rust-settings.exe，并使用普通权限运行。")
    } else {
        crate::t!("Эта страница недоступна в автономном режиме.", "This page is not available in standalone mode.", zh: "WinRust 独立模式暂不支持此设置页。")
    };
    unsafe { MessageBoxW(std::ptr::null_mut(), w(message).as_ptr(), w("WinRust").as_ptr(), MB_ICONWARNING); }
}

fn run(uri: &str) {
    if standalone() {
        return session_settings(uri);
    }
    kill_stale();
    let mut started = false;
    let mut lent = std::ptr::null_mut();
    if !explorer_shell() {
        lent = unsafe { windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, w(LENT).as_ptr()) };
        // our desktop is a window of class Progman too: with it up Explorer thinks a shell exists and starts as a plain folder host
        proc::pids("rust-explorer.exe").into_iter().filter(|&p| has_desktop(p)).for_each(proc::kill);
        // a frame host left from an earlier Explorer stays tied to that dead shell: the Settings frame it hosts is cloaked for
        // good. Without a shell its windows are not on screen anyway; COM starts a fresh one for the new Explorer.
        proc::pids("ApplicationFrameHost.exe").into_iter().for_each(proc::kill);
        mark_autostart_done();
        let _ = proc::start_shell_explorer();
        wait(200, explorer_shell);
        // the shell window appears before the immersive shell services behind it are up
        wait(150, explorer_tray);
        sleep(Duration::from_secs(1));
        started = true;
    }
    // through explorer.exe: the page opens with the user's normal token even when this process is elevated
    // Explorer that never became the shell would take the address for a folder and show a file window (#328)
    for _ in 0..if explorer_shell() { 2 } else { 0 } {
        let _ = Command::new(r"C:\Windows\explorer.exe").arg(uri).status();
        wait(80, || !proc::pids(SETTINGS).is_empty());
        // a cold start takes several seconds to make its window: raise it once it is there, not at a fixed moment
        wait(100, || proc::pids(SETTINGS).into_iter().any(showing));
        sleep(Duration::from_millis(300));
        raise();
        sleep(Duration::from_secs(3));
        raise();
        if !any_hung() {
            break;
        }
        kill_hung();
    }
    if started {
        // ends when Settings is closed, or when it hangs for good
        // the PIN / Windows Hello dialog is a process of its own hosted by Explorer's immersive shell, and Settings looks hung
        // while it waits on it: Explorer stays until both are gone (ending it under the dialog left it blank, #110)
        let (mut bad, mut shown, mut waited) = (0, false, 0);
        loop {
            let enrolling = !proc::pids(ENROLL).is_empty();
            // never on screen within a minute: it will not show any more (Explorer must not stay as the shell for good)
            if !enrolling && (bad >= 5 || proc::pids(SETTINGS).is_empty() || (!shown && waited >= 30)) {
                break;
            }
            sleep(Duration::from_secs(2));
            waited += 1;
            // closing Settings leaves its process suspended with the window cloaked: that counts as closed, but only once it
            // was on screen (while the blue splash shows, its window is still cloaked)
            let on_screen = proc::pids(SETTINGS).into_iter().any(showing);
            shown |= on_screen;
            bad = if !enrolling && (any_hung() || (shown && !on_screen)) { bad + 1 } else { 0 };
        }
        kill_stale();
        proc::kill_shell_explorers();
        let rx = std::path::PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default()).join(r"rust-explorer\rust-explorer.exe");
        if rx.is_file() && !proc::pids("rust-explorer.exe").into_iter().any(has_desktop) {
            let _ = Command::new(rx).arg("--desktop").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        }
    }
    if !lent.is_null() {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(lent) };
    }
}

/// The rust-settings page that stands for an exact `ms-settings:` address (a bare `ms-settings:` is Win+I: the first page).
/// Only these: any other address keeps going to Windows' own Settings.
fn own_page(uri: &str) -> Option<&'static str> {
    match uri.trim().to_ascii_lowercase().as_str() {
        "ms-settings:" | "ms-settings:display" | "ms-settings:nightlight" => Some("display"),
        "ms-settings:sound" => Some("sound"),
        "ms-settings:personalization" | "ms-settings:colors" | "ms-settings:personalization-colors" | "ms-settings:themes" => Some("personalization"),
        "ms-settings:powersleep" | "ms-settings:storagesense" | "ms-settings:batterysaver" => Some("power"),
        "ms-settings:network-status" | "ms-settings:network-wifi" | "ms-settings:network-wifisettings" | "ms-settings:network-vpn" | "ms-settings:network-proxy" | "ms-settings:network-mobilehotspot" => Some("network"),
        "ms-settings:bluetooth" | "ms-settings:network-airplanemode" => Some("bluetooth"),
        "ms-settings:appsfeatures" => Some("apps"),
        "ms-settings:windowsupdate" => Some("update"),
        "ms-settings:about" => Some("about"),
        _ => None,
    }
}

/// rust-settings.exe where the installer puts it: Program Files is writable by administrators only (a user-writable
/// folder would let any program swap the exe that Win+I starts).
fn own_exe() -> Option<std::path::PathBuf> {
    let exe = std::path::PathBuf::from(std::env::var_os("ProgramFiles")?).join("rust-settings").join("rust-settings.exe");
    exe.is_file().then_some(exe)
}

/// A second call while the first still waits is harmless.
pub fn open(uri: &str) {
    if standalone() {
        let uri = uri.to_string();
        std::thread::spawn(move || run(&uri));
        return;
    }
    if let (Some(page), Some(exe)) = (own_page(uri), own_exe()) {
        if Command::new(exe).arg(page).stdin(Stdio::null()).creation_flags(0x0800_0000).spawn().is_ok() {
            return;
        }
    }
    // run() ends the desktop, so the desktop cannot run it itself: it died half way, with a black screen left (#412)
    if has_desktop(std::process::id()) {
        if let Ok(me) = std::env::current_exe() {
            let _ = Command::new(me).args(["--settings", uri]).stdin(Stdio::null()).spawn();
            return;
        }
    }
    let uri = uri.to_string();
    std::thread::spawn(move || run(&uri)); // shortcut: dies with the host process, which is long-lived (reshell, topbar)
}

/// `rust-explorer --settings <address>`: the desktop's helper, lives until Settings is closed.
pub fn open_and_wait(uri: &str) {
    // A direct --settings invocation does not necessarily inherit --win10-session.
    // It must not enter the installed version's desktop teardown during a portable session.
    unsafe {
        let h = windows_sys::Win32::System::Threading::OpenEventW(0x0010_0000, 0, w(SESSION_STOP).as_ptr()); // SYNCHRONIZE
        if !h.is_null() {
            windows_sys::Win32::Foundation::CloseHandle(h);
            return session_settings(uri);
        }
    }
    run(uri);
}

#[cfg(test)]
mod tests {
    use super::own_page;

    #[test]
    fn session_targets_are_exact_and_never_helper_commands() {
        use super::{is_settings_app, session_page, SETTINGS_APP};
        assert!(is_settings_app(SETTINGS_APP));
        assert!(is_settings_app(&SETTINGS_APP.split_once('\\').unwrap().1.to_uppercase()));
        assert!(!is_settings_app(&format!("{SETTINGS_APP}.lnk")));
        for (address, page) in [("", "home"), ("display", "display"), ("network", "network"), ("NETWORK-VPN", "network"),
            ("personalization-background", "personalization"), ("apps-volume", "sound"), ("network-airplanemode", "bluetooth"),
            ("appsfeatures", "apps"), ("about", "about"), ("powersleep", "power"), ("windowsupdate", "update")] {
            assert_eq!(session_page(&format!("ms-settings:{address}")), Some(page));
        }
        for invalid in ["--nightlight", "ms-settings:--nightset", "ms-settings:display --nightlight", "ms-settings:defaultapps", "ms-settings:notifications"] {
            assert_eq!(session_page(invalid), None);
        }
    }

    #[test]
    fn lent_marker_lives_as_long_as_its_handle() {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::CreateMutexW};
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, super::w(super::LENT).as_ptr()) };
        assert!(!h.is_null());
        assert!(super::explorer_lent());
        unsafe { CloseHandle(h) };
        assert!(!super::explorer_lent(), "gone with the last handle (no Settings page is open during the test)");
    }

    #[test]
    fn only_exact_addresses_go_to_rust_settings() {
        assert_eq!(own_page("ms-settings:"), Some("display"));
        assert_eq!(own_page("MS-Settings:Sound"), Some("sound"));
        assert_eq!(own_page("ms-settings:themes"), Some("personalization"));
        assert_eq!(own_page("ms-settings:powersleep"), Some("power"));
        assert_eq!(own_page("ms-settings:network-status"), Some("network"));
        assert_eq!(own_page("ms-settings:personalization-background"), None);
        assert_eq!(own_page("ms-settings:network-wifi"), Some("network"));
        assert_eq!(own_page("ms-settings:bluetooth"), Some("bluetooth"));
        assert_eq!(own_page("ms-settings:network-mobilehotspot"), Some("network"));
        assert_eq!(own_page("ms-settings:windowsupdate"), Some("update"));
        assert_eq!(own_page("ms-settings:easeofaccess"), None);
        assert_eq!(own_page("ms-settings:sound; calc"), None);
    }
}
