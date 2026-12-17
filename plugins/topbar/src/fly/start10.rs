//! Port of RexxColder/WinRust plugins/topbar/src/start10.rs (PR #164,
//! ca8c0a9677cbdef419f439c18b018acbf872bca5), adapted to 0.8.4's filtered
//! indices, asynchronous icons and keyboard focus. See docs/Win10.md.
use super::*;

thread_local! {
    pub(super) static SEARCH_PAGE: Cell<bool> = const { Cell::new(false) };
    pub(super) static POWER_LIST: Cell<bool> = const { Cell::new(false) };
    pub(super) static EXPANDED: Cell<bool> = const { Cell::new(false) };
}

const RAIL: i32 = 48;
const LIST_L: i32 = 56;
const LIST_R: i32 = 300;
const LIST_TOP: i32 = 12;
const ROW_H: i32 = 34;
const HEAD_H: i32 = 24;
const GRID_X: i32 = 310;
const GRID_TOP: i32 = 42;
const TILE: i32 = 96;
const GAP: i32 = 4;
const TILE_COLS: i32 = 3;
const TILE_DX: i32 = TILE + GAP;

pub(super) fn visible() -> bool {
    win10::enabled() && !SEARCH_PAGE.get() && QUERY.with_borrow(String::is_empty)
}

pub(super) fn width() -> i32 {
    let room = (unsafe { GetSystemMetrics(SM_CXSCREEN) } as f32 / SCALE.get()) as i32;
    room.min(620)
}

fn initial(app: &AppEntry) -> char {
    app.sort_name().trim_start().chars().next().filter(|c| c.is_alphabetic()).unwrap_or('#').to_ascii_uppercase()
}

fn tile_cols(w: i32) -> i32 {
    ((w - 4 - GRID_X + GAP) / TILE_DX).clamp(0, TILE_COLS)
}

struct Layout10 {
    items: Vec<(RECT, Act)>,
    heads: Vec<(RECT, char)>,
    pinned: bool,
}

// All row and tile actions retain the absolute index in filtered(), including
// after a scroll, a folder expansion, a drop, or a pin/unpin in the app menu.
fn layout(w: i32, h: i32, f: &[usize], apps: &[AppEntry], pins: usize, scroll: usize, power: bool) -> Layout10 {
    let cols = tile_cols(w);
    let end = if cols == 0 { w - 8 } else { LIST_R };
    let mut out = Layout10 { items: Vec::with_capacity(40), heads: Vec::new(), pinned: pins > 0 };
    let (mut y, mut last) = (LIST_TOP, None);
    for (i, &id) in f.iter().enumerate().skip(scroll.min(f.len().saturating_sub(1))) {
        let Some(app) = apps.get(id) else { continue };
        let ch = if i < pins { '★' } else { initial(app) };
        let head = last != Some(ch);
        let need = ROW_H + if head { HEAD_H } else { 0 };
        if y + need > h - 10 { break; }
        if head {
            out.heads.push((r(LIST_L + 9, y, end, y + HEAD_H), ch));
            y += HEAD_H;
            last = Some(ch);
        }
        out.items.push((r(LIST_L, y, end, y + ROW_H), Act::App(i)));
        y += ROW_H;
    }
    // Never invent pins or write a default list. Until the first pin show a
    // small gallery of available applications, excluding synthetic folders.
    if cols > 0 {
        let limit = if pins == 0 { 9 } else { pins.min(18) };
        let candidates = f.iter().enumerate().filter(|(i, id)| {
            (pins == 0 || *i < pins) && apps.get(**id).is_some_and(|a| !a.is_group)
        });
        for (slot, (i, _)) in candidates.take(limit).enumerate() {
            let (col, line) = (slot as i32 % cols, slot as i32 / cols);
            let (x, y) = (GRID_X + TILE_DX * col, GRID_TOP + TILE_DX * line);
            if x + TILE > w - 4 || y + TILE > h - 2 { break; }
            out.items.push((r(x, y, x + TILE, y + TILE), Act::PinnedTile(i)));
        }
    }
    let rail = if EXPANDED.get() { 238.min(w) } else { RAIL };
    out.items.push((r(0, 0, rail, RAIL), Act::ExpandRail));
    out.items.push((r(0, h - RAIL * 3, rail, h - RAIL * 2), Act::Power(0)));
    out.items.push((r(0, h - RAIL * 2, rail, h - RAIL), Act::Settings("ms-settings:")));
    out.items.push((r(0, h - RAIL, rail, h), Act::PowerList));
    if power {
        for p in 1..=3 {
            let top = h - RAIL - (4 - p) * 38;
            out.items.push((r(0, top, 214.min(w), top + 38), Act::Power(p as u8)));
        }
    }
    out
}

fn current(w: i32, h: i32, f: &[usize], apps: &[AppEntry]) -> Layout10 {
    layout(w, h, f, apps, PINNED.lock().unwrap().len(), SCROLL.get(), POWER_LIST.get())
}

pub(super) fn rects(w: i32, h: i32) -> Vec<(RECT, Act)> {
    let f = filtered();
    current(w, h, &f, &APPS.lock().unwrap()).items
}

fn first_showing(f: &[usize], apps: &[AppEntry], h: i32, pins: usize, index: usize) -> usize {
    let mut free = h - LIST_TOP - 10;
    let mut first = index;
    let mut next = None;
    for i in (0..=index).rev() {
        let Some(a) = f.get(i).and_then(|&id| apps.get(id)) else { break };
        let ch = if i < pins { '★' } else { initial(a) };
        free -= ROW_H + if next == Some(ch) { 0 } else { HEAD_H };
        if free < 0 { break; }
        first = i;
        next = Some(ch);
    }
    first
}

pub(super) fn last_scroll() -> usize {
    let f = filtered();
    first_showing(&f, &APPS.lock().unwrap(), start_h(), PINNED.lock().unwrap().len(), f.len().saturating_sub(1))
}

pub(super) fn ensure_visible(index: usize) {
    let f = filtered();
    let first = first_showing(&f, &APPS.lock().unwrap(), start_h(), PINNED.lock().unwrap().len(), index);
    SCROLL.set(SCROLL.get().clamp(first, index));
}

pub(super) unsafe fn paint(dc: HDC, w: i32, h: i32, font: HFONT, small: HFONT, glyph: HFONT) {
    let f = filtered();
    let apps = APPS.lock().unwrap();
    let panel = current(w, h, &f, &apps);
    let base = rgb(31, 31, 31);
    fill(dc, r(0, 0, w, h), base, 0);
    SelectObject(dc, font);
    if tile_cols(w) > 0 {
        let title = if panel.pinned { t!("Закреплено", "Pinned", zh: "已固定") } else { t!("Приложения", "Apps", zh: "应用") };
        text(dc, title, r(GRID_X, 6, w - 10, GRID_TOP), pal().text, DT_LEFT);
    }
    if f.is_empty() {
        text(dc, t!("Загрузка…", "Loading…", zh: "正在加载…"), r(LIST_L, 12, LIST_R, 52), pal().dim, DT_LEFT);
    }
    for (rc, ch) in panel.heads {
        text(dc, &ch.to_string(), rc, pal().text, DT_LEFT);
    }
    for (rc, action) in panel.items {
        let hot = OVER.get() == Some(action);
        match action {
            Act::App(i) | Act::PinnedTile(i) => {
                let Some(app) = f.get(i).and_then(|&id| apps.get(id)) else { continue };
                let tile = matches!(action, Act::PinnedTile(_));
                let sel = !tile && SEL.get() == i && OVER.get().is_none();
                if tile {
                    fill(dc, rc, if hot { rgb(176, 176, 176) } else { rgb(55, 55, 55) }, 0);
                    if hot { fill(dc, RECT { left: rc.left + 2, top: rc.top + 2, right: rc.right - 2, bottom: rc.bottom - 2 }, rgb(69, 69, 69), 0); }
                } else if hot || sel {
                    fill(dc, rc, if hot { rgb(64, 64, 64) } else { pal().hover }, 0);
                }
                let px = if tile { sc(32) } else { sc(24) };
                let (x, y) = if tile { ((rc.left + rc.right - px) / 2, rc.top + sc(25)) } else { (rc.left + sc(5), (rc.top + rc.bottom - px) / 2) };
                if app.is_group {
                    SelectObject(dc, glyph);
                    text(dc, "\u{E8B7}", RECT { left: x, right: x + px, ..rc }, pal().text, DT_CENTER);
                    let open = app.path_str.strip_prefix(GROUP) == Some(OPEN_GROUP.lock().unwrap().as_str());
                    text(dc, if open { "\u{E70E}" } else { "\u{E70D}" }, RECT { left: rc.right - sc(28), ..rc }, pal().dim, DT_CENTER);
                } else {
                    let ic = ICONS.with_borrow_mut(|m| *m.entry(app.path.clone()).or_insert_with(|| {
                        enqueue_icon(app.path.clone(), icon_px());
                        null_mut()
                    }));
                    if !ic.is_null() { DrawIconEx(dc, x, y, ic, px, px, 0, null_mut(), DI_NORMAL); }
                }
                SelectObject(dc, if tile { small } else { font });
                let label = if tile {
                    RECT { left: rc.left + sc(6), top: rc.bottom - sc(25), right: rc.right - sc(5), ..rc }
                } else {
                    RECT { left: rc.left + sc(38), right: rc.right - sc(if app.is_group { 30 } else { 6 }), ..rc }
                };
                text(dc, &app.name, label, pal().text, DT_LEFT);
            }
            Act::Power(p @ 1..=3) => {
                let armed = CONFIRM.get() == i32::from(p);
                fill(dc, rc, if armed { rgb(142, 45, 35) } else if hot { rgb(86, 86, 86) } else { rgb(48, 48, 48) }, 0);
                SelectObject(dc, glyph);
                text(dc, ["", "\u{E708}", "\u{E777}", "\u{E7E8}"][p as usize], RECT { right: sc(RAIL), ..rc }, pal().text, DT_CENTER);
                SelectObject(dc, font);
                let label = match (p, armed) {
                    (1, _) => t!("Сон", "Sleep", zh: "睡眠"),
                    (2, false) => t!("Перезагрузка", "Restart", zh: "重启"),
                    (2, true) => t!("Подтвердить", "Confirm restart", zh: "再次点击以重启"),
                    (_, false) => t!("Завершение работы", "Shut down", zh: "关机"),
                    _ => t!("Подтвердить", "Confirm shutdown", zh: "再次点击以关机"),
                };
                text(dc, label, RECT { left: sc(RAIL), ..rc }, pal().text, DT_LEFT);
            }
            _ => {
                if action == Act::ExpandRail && EXPANDED.get() {
                    fill(dc, RECT { bottom: sc(h), ..rc }, rgb(43, 43, 43), 0);
                }
                if hot { fill(dc, rc, rgb(64, 64, 64), 0); }
                SelectObject(dc, glyph);
                let (symbol, label) = match action {
                    Act::ExpandRail => ("\u{E700}", t!("Пуск", "Start", zh: "开始")),
                    Act::Settings(_) => ("\u{E713}", t!("Параметры", "Settings", zh: "设置")),
                    Act::PowerList => ("\u{E7E8}", t!("Питание", "Power", zh: "电源")),
                    _ => ("\u{E72E}", t!("Блокировка", "Lock", zh: "锁定")),
                };
                text(dc, symbol, RECT { right: sc(RAIL), ..rc }, pal().text, DT_CENTER);
                if EXPANDED.get() {
                    SelectObject(dc, font);
                    text(dc, label, RECT { left: sc(RAIL), ..rc }, pal().text, DT_LEFT);
                }
            }
        }
    }
    SelectObject(dc, font);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_visible_rows_launch_their_original_index() {
        let apps: Vec<_> = (0..50).map(|i| AppEntry::new(format!("{}{}", (b'A' + i % 26) as char, i), wide(&format!("{i}.lnk")), false)).collect();
        let f: Vec<usize> = (0..apps.len()).rev().collect();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            SCALE.set(scale);
            for (w, h) in [(320, 316), (460, 388), (540, 500), (620, 640)] {
                for i in 0..f.len() {
                    let first = first_showing(&f, &apps, h, 9, i);
                    let view = layout(w, h, &f, &apps, 9, first, false);
                    assert!(view.items.iter().any(|(_, a)| *a == Act::App(i)));
                    for (rc, a) in &view.items {
                        assert!(rc.left >= 0 && rc.right <= sc(w) && rc.top >= 0 && rc.bottom <= sc(h));
                        assert!(rc.left < rc.right && rc.top < rc.bottom);
                        if let Act::PinnedTile(index) = a { assert!(*index < 9); }
                        let x = (rc.left + rc.right) / 2;
                        let y = (rc.top + rc.bottom) / 2;
                        assert_eq!(view.items.iter().filter(|(s, _)| s.left <= x && s.right > x && s.top <= y && s.bottom > y).count(), 1);
                    }
                }
            }
        }
        SCALE.set(1.0);
    }

    #[test]
    fn no_fabricated_pins_or_actions_on_an_empty_list() {
        let view = layout(620, 640, &[], &[], 0, 500, false);
        assert!(!view.pinned);
        assert_eq!(view.items.len(), 4);
    }

    #[test]
    fn tile_grid_fits_available_width() {
        assert_eq!([320, 410, 510, 620].map(tile_cols), [0, 1, 2, 3]);
    }

    #[test]
    fn app_index_uses_system_pinyin_when_available() {
        let mut entries = [AppEntry::new("计算器".into(), wide("calc.lnk"), false)];
        index_apps(&mut entries);
        if entries[0].roman.is_some() {
            assert_eq!(entries[0].sort_name(), "jisuanqi");
            assert_eq!(entries[0].initials, "jsq");
            assert_eq!(initial(&entries[0]), 'J');
        } else {
            assert_eq!(entries[0].sort_name(), "计算器");
        }
    }
}

#[cfg(any(test, feature = "theme-preview"))]
pub(crate) mod preview;
