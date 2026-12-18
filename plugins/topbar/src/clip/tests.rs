use super::*;

fn sample() -> Selection {
    Selection::new(4920, 2626, Toolbar::new(rect((0, 0), (3840, 2160)), 168))
}

fn button(ui: &mut Selection, i: i32) -> Action {
    let b = ui.bar.bounds;
    let pt = (b.left + (b.bottom - b.top) * i + 40, b.top + 40);
    ui.motion(pt);
    ui.down(pt);
    assert!(ui.drag.is_none());
    ui.up(pt)
}

fn saved(action: Action) -> RECT {
    let Action::Save(r) = action else { panic!("no output rectangle") };
    r
}

#[test]
fn toolbar_stays_on_trigger_monitor_and_buttons_do_not_capture_on_release() {
    for (screen, dpi) in [
        (rect((0, 0), (3840, 2160)), 168),
        (rect((3840, 706), (4920, 2626)), 96),
        (rect((1920, 300), (4480, 1740)), 144),
    ] {
        let bar = Toolbar::new(screen, dpi);
        let r = bar.bounds;
        assert!((r.left + r.right - screen.left - screen.right).abs() <= 1);
        assert!(r.top >= screen.top && r.bottom < screen.bottom);
        for (i, tool) in [Tool::Rect, Tool::Free, Tool::Window, Tool::Full, Tool::Close].into_iter().enumerate() {
            let x = r.left + (r.bottom - r.top) * i as i32 + (r.bottom - r.top) / 2;
            assert_eq!(bar.hit((x, (r.top + r.bottom) / 2)), Some(tool));
        }
    }
    let mut ui = sample();
    for (i, t) in [(1, Tool::Free), (2, Tool::Window), (0, Tool::Rect)] {
        assert!(matches!(button(&mut ui, i), Action::Stay));
        assert_eq!(ui.tool, t);
        assert!(matches!(ui.up((20, 20)), Action::Stay));
    }
    assert_eq!(coords(saved(button(&mut ui, 3))), [0, 0, 4920, 2626]);
    assert!(matches!(button(&mut ui, 4), Action::Cancel));
}

#[test]
fn drag_across_toolbar_and_coalesced_last_move() {
    let mut ui = sample();
    ui.down((4020, 1000));
    ui.motion((1920, 40));
    assert_eq!(coords(saved(ui.up((-10, 1)))), [0, 1, 4020, 1000]);
    ui.down((20, 20));
    assert!(matches!(ui.up((20, 20)), Action::Stay));
    ui.down((ui.bar.bounds.left + 10, ui.bar.bounds.top + 5));
    assert!(matches!(ui.up((50, 500)), Action::Stay));
}

#[test]
fn window_click_selects_topmost_visible_frame_not_the_toolbar_or_a_drag() {
    let mut ui = sample();
    let front = rect((10, 25), (600, 500));
    let back = rect((0, 0), (800, 600));
    ui.windows = vec![front, back];
    assert!(matches!(button(&mut ui, 2), Action::Stay));
    ui.motion((200, 300));
    assert_eq!(ui.region.map(coords), Some(coords(front)));
    ui.down((200, 300));
    assert_eq!(coords(saved(ui.up((200, 300)))), coords(front));
    ui.motion((700, 300));
    assert_eq!(ui.region.map(coords), Some(coords(back)));
    ui.motion((1000, 300));
    assert!(ui.region.is_none());
}

#[test]
fn lasso_from_closed_loop_masks_pixels_and_never_includes_toolbar() {
    let mut ui = sample();
    assert!(matches!(button(&mut ui, 1), Action::Stay));
    ui.down((10, 10));
    ui.motion((70, 10));
    ui.motion((10, 70));
    let r = saved(ui.up((10, 10)));
    assert_eq!(coords(r), [10, 10, 70, 70]);
    unsafe {
        // Test on synthetic pixels only. No screen read, clipboard or file write.
        let scr = GetDC(null_mut());
        let dc = CreateCompatibleDC(scr);
        let orig = CreateCompatibleBitmap(scr, 100, 100);
        ReleaseDC(null_mut(), scr);
        let old = SelectObject(dc, orig);
        PatBlt(dc, 0, 0, 100, 100, BLACKNESS);
        SelectObject(dc, old);
        let piece = crop(orig, r, &ui.path);
        assert!(!piece.is_null());
        SelectObject(dc, piece);
        assert_eq!(GetPixel(dc, 6, 6), 0);
        assert_eq!(GetPixel(dc, 52, 52), 0xffffff);
        SelectObject(dc, old);
        DeleteObject(piece);
        let piece = crop(orig, r, &[]);
        assert!(!piece.is_null());
        SelectObject(dc, piece);
        assert_eq!(GetPixel(dc, 52, 52), 0);
        DeleteDC(dc);
        DeleteObject(piece);
        DeleteObject(orig);
    }
}
