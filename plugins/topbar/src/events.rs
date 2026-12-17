//! topbar: window events and the keyboard hook helpers.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

thread_local! {
    pub(super) static APP_FG: Cell<HWND> = const { Cell::new(null_mut()) }; // last foreground window that is not ours: the language button acts on it
    static STATE_ONLY: RefCell<Vec<(HWND, u32)>> = const { RefCell::new(Vec::new()) };
}

// Minimize/restore changes placement, not membership. Keep the same debounce
// as a full rescan, allowing create/close/ITaskbarList to supersede a batch.
fn merge_changes<T: PartialEq>(changes: &mut Vec<T>, pending: bool, state: Option<T>) {
    match state {
        None => changes.clear(),
        Some(_) if pending && changes.is_empty() => {} // full scan already queued
        Some(item) if !changes.contains(&item) => changes.push(item),
        _ => {}
    }
}

pub(super) unsafe fn queue_buttons(bar: HWND, window: Option<HWND>) {
    let pending = WIN_DIRTY.replace(true);
    let state = window.map(|w| {
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        (w, pid)
    });
    STATE_ONLY.with_borrow_mut(|changes| merge_changes(changes, pending, state));
    if !pending && SetTimer(bar, 8, 30, None) == 0 {
        WIN_DIRTY.set(false);
        STATE_ONLY.with_borrow_mut(Vec::clear);
    }
}

pub(super) unsafe fn flush_buttons(bar: HWND) {
    KillTimer(bar, 8);
    if !WIN_DIRTY.replace(false) { return; }
    let changes = STATE_ONLY.take();
    let full = changes.is_empty() || changes.iter().any(|&(w, expected)| {
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        pid == 0 || pid != expected || !apps::button_candidate(w)
            || !BTNS.with_borrow(|b| b.iter().any(|b| b.wins.contains(&w)))
    });
    if full {
        hide_taskbar_if_shown();
        refresh_windows();
        keep_in_place(bar);
    } else {
        for (w, _) in changes {
            hide_stub(w);
            fit_normal(w);
            fit_restored(w);
        }
    }
    repaint_if_changed(bar, false);
}

/// The app window the user is typing in: the foreground window, or, while our own bar / panel / menu holds the
/// foreground (after a right click, a closed Start...), the last app window that had it.
pub(super) unsafe fn app_window() -> HWND {
    let fg = GetForegroundWindow();
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid);
    if !fg.is_null() && pid != std::process::id() {
        APP_FG.set(fg);
        return fg;
    }
    let last = APP_FG.get();
    if IsWindow(last) != 0 { last } else { fg }
}

/// Repaints (GDI+, the costly part) only when something shown changed; `tick`: every 30th tick anyway as a safety net.
pub(super) unsafe fn repaint_if_changed(hwnd: HWND, tick: bool) {
    let (last, quiet) = SIG.get();
    let s = view_sig();
    if s != last || (tick && quiet >= 30) {
        SIG.set((s, 0));
        InvalidateRect(hwnd, null(), 0);
        second::invalidate();
    } else if tick {
        SIG.set((s, quiet + 1));
    }
}

/// Window events (WINEVENT_OUTOFCONTEXT: delivered on the bar's thread inside GetMessageW). Instead of enumerating every
/// window twice a second, the bar looks again ~30 ms after something that can change a button happened.
pub(super) unsafe extern "system" fn win_event(_: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK, ev: u32, w: HWND, id: i32, child: i32, _: u32, _: u32) {
    if id != 0 || child != 0 || w.is_null() {
        return; // only whole windows (not carets, cursors, parts of controls)
    }
    if ev == 0x8001 || (ev == 0x8003 && IsWindowVisible(w) == 0) {
        sw_remove_window(w); // EVENT_OBJECT_DESTROY / HIDE (including apps that close to the tray)
    }
    let bar = BAR.load(Relaxed) as HWND;
    if bar.is_null() {
        return;
    }
    let known = || BTNS.with_borrow(|b| b.iter().any(|b| b.wins.contains(&w)));
    let candidate = || GetAncestor(w, GA_PARENT) == GetDesktopWindow() && apps::button_candidate(w);
    let relevant = match ev {
        0x0003 => {
            let mut pid = 0;
            GetWindowThreadProcessId(w, &mut pid);
            if w == GetForegroundWindow() { tray_foreground_changed(w, pid); }
            PostMessageW(bar, LANG_INPUT, 0, 0);
            if pid == windows_sys::Win32::System::Threading::GetCurrentProcessId() { return; }
            island::wake(); // back on top of the newly active app at once
            fs_update(bar); // EVENT_SYSTEM_FOREGROUND: the active button and fullscreen may change
            if known() || !candidate() {
                // Activating a button we already track only changes its highlight, not the list.
                repaint_if_changed(bar, false);
                return;
            }
            true
        }
        0x0016 | 0x0017 if known() && opt(Opt::OwnMonitor) == 0 => {
            queue_buttons(bar, Some(w));
            return;
        }
        0x8001 | 0x8003 | 0x8017 => known(), // destroy, hide, cloak
        0x800C => if known() { uncombine() } else { candidate() },
        _ => known() || candidate(),
    };
    if relevant { queue_buttons(bar, None); }
}

/// Hash of the window buttons, tray icons and system status.
pub(super) unsafe fn view_sig() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // Compact Win10 buttons draw the same underline for minimized and
    // restored windows. Foreground, grouping and attention still invalidate.
    let draw_min = !win10::enabled() || vert() || show_labels();
    BTNS.with_borrow(|buttons| for b in buttons {
        (b.pin, b.icon as usize, &b.title, b.wins.len()).hash(&mut h);
        for &w in &b.wins { (w as usize, draw_min && IsIconic(w) != 0).hash(&mut h); }
    });
    (uncombine(), GetForegroundWindow() as usize, BAT.get(), VOL.get(), WIFI.get(), INET.get(), WIRED.get(), EXPLORER_UP.load(Relaxed), clock_texts()).hash(&mut h);
    PINS.with_borrow(|pins| pins.iter().for_each(|p| (p.icon as usize, p.file_manager).hash(&mut h)));
    // A collapsed overflow only draws its chevron. Changes to its icon frames
    // and tooltip strings do not change any pixels on the primary bar.
    let visible = bar_idx();
    TAPPS.with_borrow(|icons| tray_pixels(icons, &visible, &mut h));
    h.finish()
}

fn tray_pixels(icons: &[TIcon], visible: &[usize], h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    (icons.iter().filter(|x| !x.hidden).count() > visible.len()).hash(h);
    for &i in visible {
        let x = &icons[i];
        (x.hwnd as usize, x.uid, x.icon as usize).hash(h);
    }
}

/// Presses the keys in order, releases them in reverse (e.g. Win+A).
pub(super) unsafe fn keys(vks: &[u16]) {
    let send = |vk: u16, up: bool| {
        let mut i: INPUT = zeroed();
        i.r#type = INPUT_KEYBOARD;
        i.Anonymous.ki.wVk = vk;
        i.Anonymous.ki.dwFlags = if up { KEYEVENTF_KEYUP } else { 0 };
        SendInput(1, &i, size_of::<INPUT>() as i32);
    };
    vks.iter().for_each(|&v| send(v, false));
    vks.iter().rev().for_each(|&v| send(v, true));
}

#[cfg(test)]
mod cpu_tests {
    use super::*;

    #[test]
    fn full_rescan_wins_a_burst_of_minimize_events() {
        let mut batch = Vec::new();
        merge_changes(&mut batch, false, Some(7));
        merge_changes(&mut batch, true, Some(7));
        merge_changes(&mut batch, true, Some(8));
        assert_eq!(batch, [7, 8]);
        merge_changes(&mut batch, true, None);
        merge_changes(&mut batch, true, Some(9));
        assert!(batch.is_empty());
    }

    #[test]
    fn collapsed_icons_change_only_the_chevron() {
        use std::hash::Hasher;
        let digest = |icons: &[TIcon], shown: &[usize]| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            tray_pixels(icons, shown, &mut h);
            h.finish()
        };
        let mut icons = [TIcon { hwnd: null_mut(), uid: 7, guid: [0; 16], icon: null_mut(),
            cb: 0, ver: 0, hidden: false, tip: String::new(), key: String::new() }];
        let collapsed = digest(&icons, &[]);
        let pinned = digest(&icons, &[0]);
        icons[0].tip = "new".into();
        assert_eq!(pinned, digest(&icons, &[0]));
        icons[0].icon = std::ptr::dangling_mut();
        assert_ne!(pinned, digest(&icons, &[0]));
        assert_eq!(collapsed, digest(&icons, &[]));
        icons[0].hidden = true;
        assert_ne!(collapsed, digest(&icons, &[]));
        assert_eq!(digest(&[], &[]), digest(&icons, &[]));
    }
}
