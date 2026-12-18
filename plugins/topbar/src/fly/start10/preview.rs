//! Opt-in, offscreen rendering test. No windows, hooks or clipboard operations.
use super::*;
use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateBitmapFromHBITMAP, GdipDisposeImage, GdipSaveImageToFile, GpBitmap, GpImage};

unsafe fn render(dir: &std::path::Path, name: &str, w: i32, h: i32, draw: impl FnOnce(HDC)) {
    let scr = GetDC(null_mut());
    let dc = CreateCompatibleDC(scr);
    let bmp = CreateCompatibleBitmap(scr, w, h);
    ReleaseDC(null_mut(), scr);
    let old = SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT as i32);
    draw(dc);
    SelectObject(dc, old);
    DeleteDC(dc);
    let mut gb: *mut GpBitmap = null_mut();
    assert_eq!(GdipCreateBitmapFromHBITMAP(bmp, null_mut(), &mut gb), 0);
    let png = windows_sys::core::GUID { data1: 0x557c_f406, data2: 0x1a04, data3: 0x11d3, data4: [0x9a, 0x73, 0x00, 0x00, 0xf8, 0x1e, 0xf3, 0x2e] };
    assert_eq!(GdipSaveImageToFile(gb as *mut GpImage, wide(&dir.join(name).to_string_lossy()).as_ptr(), &png, null()), 0);
    GdipDisposeImage(gb as *mut GpImage);
    DeleteObject(bmp);
}

#[cfg_attr(test, test)]
#[cfg_attr(test, ignore = "requires WINRUST_STYLE=win10 and WIN10_PREVIEW_DIR; run in a separate test process")]
pub(crate) fn win10_preview() {
    let out = PathBuf::from(std::env::var_os("WIN10_PREVIEW_DIR").unwrap());
    assert!(win10::enabled());
    unsafe {
        let (mut token, mut init): (usize, GdiplusStartupInput) = (0, zeroed());
        init.GdiplusVersion = 1;
        assert_eq!(GdiplusStartup(&mut token, &init, null_mut()), 0);
        let mut icons = Vec::new();
        let names = ["文件资源管理器", "设置", "画图", "记事本", "计算器", "照片", "音乐", "视频", "文档", "网络", "回收站", "打印机"];
        for (i, index) in [3, 21, 71, 70, 137, 142, 116, 115, 1, 17, 31, 16].into_iter().enumerate() {
            let mut icon = null_mut();
            ExtractIconExW(wide("shell32.dll").as_ptr(), index, &mut icon, null_mut(), 1);
            if icon.is_null() { icon = LoadIconW(null_mut(), IDI_APPLICATION); }
            let path = wide(&format!("example-{i}.lnk"));
            APPS.lock().unwrap().push(AppEntry::new(names[i].into(), path.clone(), false));
            ICONS.with_borrow_mut(|cache| cache.insert(path, icon));
            icons.push(icon);
        }
        index_apps(&mut APPS.lock().unwrap());
        BTNS.set(icons.iter().enumerate().map(|(i, &icon)| Btn {
            pin: None, icon, wins: if (1..=3).contains(&i) { vec![i as HWND] } else { vec![] },
            mon: 0, title: String::new(),
        }).collect());
        LANG_LABEL.set("中".into());
        VOL.set((45, false));
        for scale in [1.0, 1.25, 1.5, 2.0] {
            SCALE.set(scale);
            assert_eq!(bar_h(), sc(40));
            let l = crate::layout(sc(1366));
            assert_eq!(l.btn_pos(0), 0);
            assert!(l.btn_pos(11) + l.btn_width(11) <= l.apps.0);
            assert_eq!(l.lead_pos(SEARCH), Some(l.btn_width(0)));
        }
        SCALE.set(1.0);
        // Exercise the same hit path as an actual mouse click, without opening an app.
        let app_actions = rects(width(), start_h());
        for (rc, action) in app_actions {
            let hit = act_at(Kind::Start, (rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
            assert!(hit.is_some_and(|(_, a)| a == action));
        }
        SEARCH_PAGE.set(true);
        assert!(!visible());
        SEARCH_PAGE.set(false);
        assert!(visible());
        render(&out, "Taskbar.png", 1366, bar_h(), |dc| {
            crate::paint::render_bar(null_mut(), dc, r(0, 0, 1366, bar_h()), 255);
        });
        let [font, small, glyph, _] = bar_fonts();
        render(&out, "Start.png", 620, 640, |dc| paint(dc, 620, 640, font, small, glyph));
        SEARCH_PAGE.set(true);
        home::MODE.set(home::NAME);
        FILTER_CACHE.set(None);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            SCALE.set(scale);
            let mut hits = 0;
            for (rc, act) in crate::fly::rects(Kind::Start) {
                if matches!(act, Act::HomeOrder(_)) {
                    assert!(act_at(Kind::Start, (rc.left + rc.right)/2, (rc.top + rc.bottom)/2).is_some_and(|(_, a)| a == act));
                    assert!(rc.bottom < sc(list_y()));
                    hits += 1;
                }
            }
            assert_eq!(hits, 3);
        }
        SCALE.set(1.0);
        let (w,h) = size(Kind::Start);
        render(&out, "Search.png", w, h, |dc| draw::preview_search(dc, w, h, [font,small,glyph]));
    }
}
