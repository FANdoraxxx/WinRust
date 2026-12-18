//! topbar: run (split out of main.rs; shares its items through `super::*`).
use super::*;


use std::sync::atomic::{AtomicU32, AtomicUsize};

static TILE_KEY_DOWN: AtomicBool = AtomicBool::new(false);
// The hook runs on one message thread. Keep only modifier bits and ownership of S.
#[derive(Clone, Copy, Default)]
struct Chord {
    win: u8,
    shift: u8,
    solo: bool,
    owns_s: bool,
}

thread_local! { static CHORD: Cell<Chord> = Cell::new(Chord::default()); }

impl Chord {
    /// A repeat cannot re-arm Start after a shortcut. A release for the other Win is irrelevant.
    fn edge(&mut self, key: u32, down: bool) -> bool {
        let before = self.win;
        self.win = win_down_after(before, key, down);
        if matches!(key as u16, VK_LWIN | VK_RWIN) {
            if down && before == 0 { self.solo = self.shift == 0; }
            return !down && before != 0 && self.win == 0 && std::mem::take(&mut self.solo);
        }
        if down { self.solo = false; }
        let bit = match key as u16 { VK_LSHIFT => 1, VK_RSHIFT => 2, VK_SHIFT => 4, _ => 0 };
        if down { self.shift |= bit; } else { self.shift &= !bit; }
        if before != 0 && self.win == 0 { *self = Self::default(); } // Win+L switches desktop
        false
    }

    fn swallow_s(&mut self, down: bool) -> bool {
        let owned = self.owns_s;
        if !down { self.owns_s = false; }
        owned
    }
}

pub(super) const CLIP_HOTKEY: usize = 0x351;
pub(super) const SYNC_HOTKEY: u32 = WM_APP + 68;

/// OS-level fallback when the hook misses a chord. A swallowed key never dispatches WM_HOTKEY.
pub(super) unsafe fn sync_snip_hotkey(bar: HWND) {
    if !winrust_common::settings::standalone() { return; }
    UnregisterHotKey(bar, CLIP_HOTKEY as i32);
    if opt(Opt::NoSnip) == 0 {
        RegisterHotKey(bar, CLIP_HOTKEY as i32, MOD_WIN | MOD_SHIFT | MOD_NOREPEAT, b'S' as u32);
    }
}
static WIN_HELD: AtomicU32 = AtomicU32::new(0); // Win+key still down: auto-repeat must not re-fire the action
static PREV_DESKTOP: AtomicUsize = AtomicUsize::new(usize::MAX);

/// The Win keys Windows still holds down although their release already went by.
fn stuck_win(seen: u8, system: u8) -> u8 {
    system & !seen
}

/// Tracks LWin (1) and RWin (2) from events the hook sees; Win+L clears them because the release goes to the Secure Desktop.
fn win_down_after(seen: u8, vk: u32, down: bool) -> u8 {
    if vk == b'L' as u32 && down && seen != 0 {
        return 0;
    }
    let bit = match vk as u16 { VK_LWIN => 1, VK_RWIN => 2, _ => return seen };
    if down { seen | bit } else { seen & !bit }
}

/// (current index, desktop count) from the registry.
fn desktops() -> Option<(usize, usize)> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
    let key = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
    let get = |name: &str| -> Option<Vec<u8>> {
        let n = wide(name);
        let mut buf = vec![0u8; 1024];
        let mut len = buf.len() as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), n.as_ptr(), RRF_RT_REG_BINARY, null_mut(), buf.as_mut_ptr().cast(), &mut len) };
        (r == 0).then(|| { buf.truncate(len as usize); buf })
    };
    index_in(&get("VirtualDesktopIDs")?, &get("CurrentVirtualDesktop")?)
}

fn index_in(ids: &[u8], cur: &[u8]) -> Option<(usize, usize)> {
    let i = ids.as_chunks::<16>().0.iter().position(|c| c == cur)?;
    Some((i, ids.len() / 16))
}

/// Switches to virtual desktop `target` using Ctrl+Win+Left/Right (Win is already held by the user).
/// shortcut: relies on Windows' own virtual desktop shortcuts being enabled.
fn switch_desktop(target: usize) {
    let Some((cur, count)) = desktops() else { return };
    if target == cur || target >= count { return }
    PREV_DESKTOP.store(cur, Relaxed);
    let key = if target > cur { VK_RIGHT } else { VK_LEFT };
    let tap = |vk: u16, up: bool| {
        let mut i: INPUT = unsafe { zeroed() };
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 };
        i
    };
    let seq = [tap(VK_CONTROL, false), tap(key, false), tap(key, true), tap(VK_CONTROL, true)];
    for _ in 0..cur.abs_diff(target) {
        unsafe { SendInput(seq.len() as u32, seq.as_ptr(), size_of::<INPUT>() as i32) };
    }
}

/// The Windows "Run" box. `rundll32 shell32.dll,#61` cannot do it: ordinal 61 is RunFileDlg(hwnd, icon, dir, title,
/// prompt, flags) and rundll32 passes other arguments. Its own thread: the box runs a modal loop until closed.
pub(crate) fn run_dialog() {
    std::thread::spawn(|| unsafe {
        let sh = LoadLibraryW(wide("shell32.dll").as_ptr());
        if let Some(f) = GetProcAddress(sh, 61 as *const u8) {
            type RunFileDlg = unsafe extern "system" fn(HWND, HICON, *const u16, *const u16, *const u16, u32);
            std::mem::transmute::<_, RunFileDlg>(f)(null_mut(), null_mut(), null(), null(), null(), 0);
        }
    });
}

/// Win+R and the Start menu's "Run": rs-launcher's own Run mode when it runs (history, folder completion, the WinRust
/// look), else the Windows box.
pub(crate) unsafe fn run_box() {
    let mut h: HWND = null_mut();
    EnumWindows(Some(find_launcher), &mut h as *mut _ as LPARAM);
    if h.is_null() {
        return run_dialog();
    }
    let mut pid = 0;
    GetWindowThreadProcessId(h, &mut pid);
    AllowSetForegroundWindow(pid); // the card must take the keyboard, or the typing goes to the window below
    PostMessageW(h, WM_HOTKEY, 2, 0); // id 2: Run mode (1 is its Alt+Space)
}

/// Win key on its own opens our Start. Runs on its own thread so a busy bar can never stall the system keyboard.
pub(crate) unsafe extern "system" fn kb_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        let down0 = w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize;
        // On release only: never enqueue a poll for ordinary typing or the key-repeat stream.
        if !down0 && matches!(k.vkCode as u16, VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL
            | VK_MENU | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN | VK_KANA | VK_KANJI | VK_CONVERT | VK_NONCONVERT) {
            let bar = BAR.load(Relaxed) as HWND;
            if !bar.is_null() { PostMessageW(bar, LANG_INPUT, 0, 0); }
        }
        // without explorer nobody handles the volume keys, and Surface's power + volume-up arrives as an injected Win+PrtSc
        // (the injected events are skipped below, so these two are taken before that check)
        if !EXPLORER_UP.load(Relaxed) {
            if let Some(cmd) = media_keys::command(k.vkCode as u16)
                && winrust_common::settings::standalone()
                && media_keys::dispatch(cmd, down0, || {
                    let bar = BAR.load(Relaxed) as HWND;
                    !bar.is_null() && PostMessageW(bar, MEDIA_KEY, cmd as usize, 0) != 0
                })
            {
                if down0 { CHORD.set(Chord { solo: false, ..CHORD.get() }); }
                return 1;
            }
            let vol = [(VK_VOLUME_UP, 0), (VK_VOLUME_DOWN, 1), (VK_VOLUME_MUTE, 2)].into_iter().find(|&(vk, _)| k.vkCode == vk as u32);
            if let Some((_, v)) = vol {
                if down0 {
                    PostMessageW(BAR.load(Relaxed) as HWND, VOLKEY, v, 0);
                }
                return 1;
            }
            if k.vkCode == VK_SNAPSHOT as u32 && k.flags & LLKHF_INJECTED != 0 {
                if down0 {
                    PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 1, 0);
                }
                return 1;
            }
        }
        if k.flags & LLKHF_INJECTED == 0 {
            let mut chord = CHORD.get();
            let start = chord.edge(k.vkCode, down0);
            let eat = k.vkCode == b'S' as u32 && chord.swallow_s(down0);
            CHORD.set(chord);
            if eat { return 1; }
            let standalone = winrust_common::settings::standalone();
            if start {
                // Without Explorer no other Start needs masking. Keep the hardware release intact;
                // synthesizing another Win-up here can race the next press.
                let sent = !standalone && win_release(k.vkCode as u16);
                PostMessageW(BAR.load(Relaxed) as HWND, WIN_START, 0, 0);
                if sent { return 1; }
            }
            if !standalone && !matches!(k.vkCode as u16, VK_LWIN | VK_RWIN) && down0 {
                let sys = (GetAsyncKeyState(VK_LWIN as i32) < 0) as u8 | ((GetAsyncKeyState(VK_RWIN as i32) < 0) as u8) << 1;
                let stuck = stuck_win(chord.win, sys);
                for (bit, vk) in [(1, VK_LWIN), (2, VK_RWIN)] {
                    if stuck & bit != 0 { win_release(vk); }
                }
            }
            if !down0 && WIN_HELD.load(Relaxed) == k.vkCode {
                WIN_HELD.store(0, Relaxed); // also when Win was let go first
            }
            // Win+Shift+S is our own region clipper (also under Explorer); without explorer nobody opens the screen
            // capture either: PrtSc (when Windows is set to snip with it; otherwise it copies the screen by itself) does it here
            let held = |vk: u16| match vk {
                VK_LWIN if chord.win & 1 != 0 => true,
                VK_RWIN if chord.win & 2 != 0 => true,
                VK_SHIFT if chord.shift != 0 => true,
                _ => GetAsyncKeyState(vk as i32) < 0,
            };
            // Ctrl+Alt+T runs the same tiling action as the bar settings window, once per key press.
            if k.vkCode == b'T' as u32 {
                if !down0 {
                    if TILE_KEY_DOWN.swap(false, Relaxed) { return 1; }
                } else if held(VK_CONTROL) && held(VK_MENU) && !held(VK_SHIFT) && !held(VK_LWIN) && !held(VK_RWIN) {
                    if !TILE_KEY_DOWN.swap(true, Relaxed) {
                        PostMessageW(BAR.load(Relaxed) as HWND, TILE_WINDOWS, 0, 0);
                    }
                    return 1;
                }
            }
            let capture = crate::snip::owned(opt(Opt::NoSnip) != 0, EXPLORER_UP.load(Relaxed), k.vkCode, down0, held(VK_LWIN) || held(VK_RWIN), held(VK_SHIFT));
            if let Some(capture) = capture {
                if down0 {
                    if capture == crate::snip::Snip::WinShiftS {
                        chord.owns_s = true;
                        CHORD.set(chord);
                    }
                    if !standalone && capture == crate::snip::Snip::WinShiftS {
                        // a key between Win down and up, so Windows does not open its Start menu on the release
                        keybd_event(0xE8, 0, 0, 0);
                        keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    }
                    PostMessageW(BAR.load(Relaxed) as HWND, SNIP, (capture == crate::snip::Snip::PrtSc) as usize, 0); // wp 1: PrtSc, 0: Win+Shift+S
                }
                return 1;
            }
            // Win+1..9: the n-th app button of the bar (Windows 11 taskbar behaviour)
            if (0x31..=0x39).contains(&k.vkCode) && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_NUM, k.vkCode as usize - 0x31, 0);
                }
                return 1;
            }
            // Win+Ctrl+1..3 -> virtual desktop 1..3, Win+` -> previous desktop (consolidated here so one elevated hook owns all Win+ chords)
            let desktop_id = match k.vkCode {
                0x31..=0x33 if held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) => Some(k.vkCode as usize - 0x31),
                0xC0 if !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) => Some(usize::MAX),
                _ => None,
            };
            if let Some(id) = desktop_id && (held(VK_LWIN) || held(VK_RWIN)) {
                if down0 && WIN_HELD.swap(k.vkCode, Relaxed) != k.vkCode {
                    keybd_event(0xE8, 0, 0, 0);
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    std::thread::spawn(move || switch_desktop(if id == usize::MAX { PREV_DESKTOP.load(Relaxed) } else { id }));
                }
                return 1;
            }
            // Win+Space / Win+Shift+Space: without explorer nobody switches the keyboard layout (Alt+Shift still works, the
            // system handles that one itself). Our own Start in front: the system switcher's request never reaches the elevated
            // bar (UIPI drops it), so it is done here too (#105).
            if (!system_switcher() || own_foreground()) && k.vkCode == VK_SPACE as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) {
                if down0 {
                    keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    PostMessageW(BAR.load(Relaxed) as HWND, NEXT_LANG, held(VK_SHIFT) as usize, 0);
                }
                return 1;
            }
            // Win+E / Win+D / Win+I: handled in this elevated hook (not in unelevated reshell, where UIPI drops Win-up whenever
            // an elevated popup like Win+X takes focus, leaving Win stuck).
            if matches!(k.vkCode, 0x45 | 0x44 | 0x49) && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 && WIN_HELD.swap(k.vkCode, Relaxed) != k.vkCode {
                    keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    match k.vkCode {
                        0x45 => { std::thread::spawn(|| unsafe { open(&wide(winrust_common::THIS_PC)); }); }
                        0x44 => { std::thread::spawn(winrust_common::desktop::toggle); }
                        _ => { std::thread::spawn(|| winrust_common::settings::open("ms-settings:")); }
                    }
                }
                return 1;
            }
            // Win+R: always our Run box, also while Explorer runs (lent to Settings, or not replaced): its own box is the plain one
            if k.vkCode == b'R' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    run_box();
                }
                return 1;
            }
            // Win+S: our search card when it runs (rust-search switches Windows' own search off, so Win+S opened nothing)
            if k.vkCode == b'S' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if standalone {
                    if down0 {
                        chord.owns_s = true;
                        CHORD.set(chord);
                        PostMessageW(BAR.load(Relaxed) as HWND, WIN_SEARCH, 0, 0);
                    }
                    return 1;
                }
                let h = FindWindowW(wide("rs_launcher").as_ptr(), null());
                if !h.is_null() {
                    if down0 {
                        keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                        keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                        let mut pid = 0;
                        GetWindowThreadProcessId(h, &mut pid);
                        AllowSetForegroundWindow(pid);
                        PostMessageW(h, WM_HOTKEY, 1, 0); // id 1: search mode, like its Alt+Space
                    }
                    return 1;
                }
            }
            // Win+V: clipboard history is Explorer's; without it, ours (#171)
            if !EXPLORER_UP.load(Relaxed) && k.vkCode == b'V' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_V, 0, 0);
                }
                return 1;
            }
            // Win+. / Win+;: emoji picker is Explorer's; without it, ours (#581)
            if !EXPLORER_UP.load(Relaxed)
                && (k.vkCode == VK_OEM_PERIOD as u32 || k.vkCode == VK_OEM_1 as u32)
                && (held(VK_LWIN) || held(VK_RWIN))
                && !held(VK_CONTROL)
                && !held(VK_MENU)
                && !held(VK_SHIFT)
            {
                if down0 {
                    keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_EMOJI, 0, 0);
                }
                return 1;
            }
            // Win+X: our power-user menu (the one Start's right click opens); Explorer's needs its own taskbar, which is hidden
            if k.vkCode == b'X' as u32 && (held(VK_LWIN) || held(VK_RWIN)) && !held(VK_CONTROL) && !held(VK_MENU) && !held(VK_SHIFT) {
                if down0 {
                    keybd_event(0xE8, 0, 0, 0); // a key between Win down and up: no Start menu on release
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                    PostMessageW(BAR.load(Relaxed) as HWND, WIN_X, 0, 0);
                }
                return 1;
            }
            let down = w == WM_KEYDOWN as usize || w == WM_SYSKEYDOWN as usize;
            let bar = BAR.load(Relaxed) as HWND;
            // Alt+Tab: our own switcher. Without explorer Windows only flips to the next window blindly, and a fullscreen
            // game often takes the focus straight back.
            if k.vkCode == VK_TAB as u32 && k.flags & LLKHF_ALTDOWN != 0 && GetAsyncKeyState(VK_CONTROL as i32) >= 0 {
                if down {
                    SWITCHING.store(true, Relaxed);
                    PostMessageW(bar, ALT_TAB, (GetAsyncKeyState(VK_SHIFT as i32) < 0) as usize, 0);
                }
                return 1;
            }
            if SWITCHING.load(Relaxed) {
                if k.vkCode == VK_ESCAPE as u32 && down {
                    SWITCHING.store(false, Relaxed);
                    PostMessageW(bar, ALT_UP, 1, 0);
                    return 1;
                }
                // the switcher owns these keys while open (they must not reach the app behind it, #92)
                if matches!(k.vkCode as u16, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_DELETE | VK_RETURN) {
                    if down {
                        match k.vkCode as u16 {
                            VK_LEFT | VK_UP => { PostMessageW(bar, ALT_TAB, 1, 0); }
                            VK_RIGHT | VK_DOWN => { PostMessageW(bar, ALT_TAB, 0, 0); }
                            VK_DELETE => { PostMessageW(bar, ALT_UP, 2, 0); }
                            _ => {
                                // Enter: switch now; the Alt release afterwards must not open the menu bar
                                SWITCHING.store(false, Relaxed);
                                PostMessageW(bar, ALT_UP, 0, 0);
                                keys(&[0xE8]);
                            }
                        }
                    }
                    return 1;
                }
                if matches!(k.vkCode as u16, VK_LMENU | VK_RMENU | VK_MENU) && !down {
                    SWITCHING.store(false, Relaxed);
                    keys(&[0xE8]); // the target app must not take the lone Alt release as "open the menu bar"
                    PostMessageW(bar, ALT_UP, 0, 0);
                }
            }
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

#[cfg(test)]
mod tests {
    use super::{index_in, stuck_win, win_down_after};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_LWIN, VK_RWIN};

    #[test]
    fn repeated_win_taps_do_not_need_a_synthetic_key() {
        let mut c = super::Chord::default();
        for key in [VK_LWIN, VK_LWIN, VK_RWIN, VK_LWIN] {
            assert!(!c.edge(key as u32, true));
            assert!(!c.edge(key as u32, true));
            assert!(c.edge(key as u32, false));
            assert!(!c.edge(key as u32, false));
        }
    }

    #[test]
    fn screenshot_consumes_repeats_until_s_up_for_both_modifier_orders() {
        use super::{VK_LSHIFT,VK_RSHIFT};
        for (a, b) in [(VK_LWIN, VK_RSHIFT), (VK_LSHIFT, VK_RWIN)] {
            let mut c = super::Chord::default();
            for k in [a, b, b'S' as u16] { assert!(!c.edge(k as u32, true)); }
            assert_eq!(crate::snip::owned(false,false,b'S' as u32,true,c.win!=0,c.shift!=0), Some(crate::snip::Snip::WinShiftS));
            c.owns_s = true;
            assert!(!c.edge(a as u32, false));
            assert!(!c.edge(b as u32, false));
            assert!(c.swallow_s(true));
            assert!(c.swallow_s(false));
            assert!(!c.swallow_s(true));
            assert_eq!((c.win,c.shift), (0,0));
        }
    }

    #[test]
    fn only_a_released_win_key_is_stuck() {
        assert_eq!(stuck_win(0, 1), 1);
        assert_eq!(stuck_win(1, 1), 0); // really held
        assert_eq!(stuck_win(2, 3), 1);
        assert_eq!(stuck_win(1, 0), 0); // Windows cannot say (an elevated app in front)
    }

    #[test]
    fn win_down_clears_on_release_and_win_l() {
        let m = win_down_after(0, VK_LWIN as u32, true);
        assert_eq!(m, 1);
        assert_eq!(win_down_after(m, b'E' as u32, true), 1);
        assert_eq!(win_down_after(m, b'L' as u32, true), 0); // Win+L goes to Secure Desktop
        assert_eq!(win_down_after(0, b'L' as u32, true), 0);
        let both = win_down_after(m, VK_RWIN as u32, true);
        assert_eq!(win_down_after(both, VK_LWIN as u32, false), 2);
    }

    #[test]
    fn finds_desktop_index() {
        let ids = [[1u8; 16], [2; 16], [3; 16]].concat();
        assert_eq!(index_in(&ids, &[2; 16]), Some((1, 3)));
        assert_eq!(index_in(&ids, &[9; 16]), None);
    }
}

// ---------- drawing ----------
