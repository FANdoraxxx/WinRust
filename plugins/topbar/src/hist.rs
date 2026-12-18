//! In-memory clipboard history. Never persist copied text or images.
pub(crate) mod image;
use std::{cell::{Cell, RefCell}, rc::Rc};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const MAX: usize = 25;
const BUDGET: usize = 64 * 1024 * 1024;
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;

#[derive(PartialEq)]
enum Entry { Text(String), Image(image::Picture) }

impl Entry {
    fn bytes(&self) -> usize {
        match self { Self::Text(s) => s.len(), Self::Image(p) => p.dib.len() }
    }

    fn row(&self) -> crate::fly::MItem {
        match self {
            Self::Text(s) => crate::fly::MItem::new(label(s)),
            Self::Image(p) => {
                let name = winrust_common::t!("Изображение", "Image", zh: "图片", tw: "圖片", ja: "画像");
                let mut row = crate::fly::MItem::new(format!("{name}   {} × {}", p.w, p.h));
                row.preview = Some(p.preview());
                row
            }
        }
    }

    unsafe fn restore(&self, bar: HWND) -> bool {
        match self {
            Self::Text(s) => set_text(bar, s),
            Self::Image(p) => set_data(bar, CF_DIB, &p.dib),
        }
    }
}

thread_local! {
    static HIST: RefCell<Vec<Rc<Entry>>> = const { RefCell::new(Vec::new()) };
    static LAST: Cell<Option<u32>> = const { Cell::new(None) };
}

pub unsafe fn init(bar: HWND) {
    AddClipboardFormatListener(bar);
}

fn push(v: &mut Vec<Rc<Entry>>, entry: Entry, limit: usize) {
    if entry.bytes() > limit || matches!(&entry, Entry::Text(s) if s.trim().is_empty()) { return; }
    v.retain(|x| **x != entry);
    v.insert(0, Rc::new(entry));
    let mut left = limit;
    let n = v.iter().take(MAX).take_while(|e| {
        let Some(rest) = left.checked_sub(e.bytes()) else { return false };
        left = rest;
        true
    }).count();
    v.truncate(n);
}

fn format(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe { RegisterClipboardFormatW(w.as_ptr()) }
}

unsafe fn read(id: u32) -> Option<Entry> {
    unpack(id, GetClipboardData(id))
}

unsafe fn unpack(id: u32, handle: HANDLE) -> Option<Entry> {
    if handle.is_null() { return None; }
    let len = GlobalSize(handle);
    if len == 0 || len > BUDGET { return None; }
    let p = GlobalLock(handle);
    if p.is_null() { return None; }
    let value = if id == CF_DIB {
        image::Picture::read(std::slice::from_raw_parts(p.cast(), len)).map(Entry::Image)
    } else {
        let units = std::slice::from_raw_parts(p.cast::<u16>(), len / 2);
        let n = units.iter().position(|&x| x == 0).unwrap_or(units.len());
        Some(Entry::Text(String::from_utf16_lossy(&units[..n])))
    };
    GlobalUnlock(handle);
    value
}

pub unsafe fn on_update(bar: HWND) {
    let seq = GetClipboardSequenceNumber();
    if (seq != 0 && LAST.get() == Some(seq)) || OpenClipboard(bar) == 0 { return; }
    // Check privacy markers under the same clipboard lock as the data.
    let private = ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "Clipboard Viewer Ignore"].iter().any(|f| IsClipboardFormatAvailable(format(f)) != 0);
    let mut entry = None;
    if !private {
        // Windows synthesizes CF_DIB from CF_BITMAP screenshots and CF_DIBV5.
        if IsClipboardFormatAvailable(CF_DIB) != 0 { entry = read(CF_DIB); }
        if entry.is_none() && IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 { entry = read(CF_UNICODETEXT); }
    }
    LAST.set(Some(GetClipboardSequenceNumber()));
    CloseClipboard();
    if let Some(e) = entry { HIST.with_borrow_mut(|v| push(v, e, BUDGET)); }
}

pub(crate) unsafe fn set_text(bar: HWND, s: &str) -> bool {
    let w: Vec<u16> = s.encode_utf16().chain([0]).collect();
    set_data(bar, CF_UNICODETEXT, std::slice::from_raw_parts(w.as_ptr().cast(), w.len() * 2))
}

unsafe fn set_data(bar: HWND, id: u32, bytes: &[u8]) -> bool {
    let Some(g) = pack(bytes) else { return false };
    if OpenClipboard(bar) == 0 { GlobalFree(g); return false; }
    let ok = EmptyClipboard() != 0 && !SetClipboardData(id, g).is_null();
    CloseClipboard();
    if !ok { GlobalFree(g); }
    ok
}

unsafe fn pack(bytes: &[u8]) -> Option<HGLOBAL> {
    let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if g.is_null() { return None; }
    let p = GlobalLock(g);
    if p.is_null() { GlobalFree(g); return None; }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast(), bytes.len());
    GlobalUnlock(g);
    Some(g)
}

/// One line of the menu: the text on one line, cut to a readable length.
fn label(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 60 { format!("{}…", one.chars().take(60).collect::<String>()) } else { one }
}

/// Win+V: the history as a menu at the middle of the bar; the pick is pasted into the window that was in front.
pub unsafe fn show(bar: HWND, cx: i32) {
    let target = GetForegroundWindow();
    on_update(bar); // initial clipboard, or retry an update held by another process
    let v = HIST.with_borrow(|v| v.clone());
    if v.is_empty() {
        let items = vec![crate::fly::MItem::new(winrust_common::t!("Буфер обмена пуст: скопируйте текст", "The clipboard history is empty: copy some text", ja: "クリップボードの履歴は空です。テキストをコピーしてください", pt: "O histórico da área de transferência está vazio: copie um texto", zh: "剪贴板历史为空：请复制图片或文本", es: "El historial del portapapeles está vacío: copia algún texto", de: "Der Zwischenablageverlauf ist leer: Kopieren Sie etwas Text", fr: "L’historique du presse-papiers est vide : copiez du texte", tr: "Pano geçmişi boş: bir şeyler kopyala", tw: "剪貼簿歷程記錄是空的：請複製一些文字"))];
        return crate::fly::menu(cx, None, items, |_| {});
    }
    let mut items: Vec<crate::fly::MItem> = v.iter().map(|e| e.row()).collect();
    let snapshot: Vec<_> = v.iter().map(Rc::downgrade).collect();
    items.push(crate::fly::MItem::new(winrust_common::t!("Очистить всё", "Clear all", ja: "すべてクリア", pt: "Limpar tudo", zh: "全部清除", es: "Borrar todo", de: "Alle löschen", fr: "Tout effacer", tr: "Hepsini temizle", tw: "全部清除")).sep());
    let bar = bar as usize;
    crate::fly::menu(cx, None, items, move |i| {
        let Some(weak) = snapshot.get(i) else {
            return HIST.with_borrow_mut(|h| h.clear());
        };
        if weak.upgrade().is_some_and(|entry| entry.restore(bar as HWND)) && !target.is_null() {
            crate::force_fg(target);
            crate::keys(&[VK_CONTROL, b'V' as u16]);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the same HGLOBAL path as the clipboard, without touching the user's data.
    #[test]
    fn bitmap_history_round_trip() {
        use windows_sys::Win32::Graphics::Gdi::*;
        unsafe {
            let (w, h) = (48, 25);
            let mut dib = vec![0u8; 40 + w * h * 4];
            dib[0] = 40; dib[4] = w as u8; dib[8] = h as u8; dib[12] = 1; dib[14] = 32;
            dib[40..].fill(127);
            let first = pack(&dib).unwrap();
            let image = unpack(CF_DIB, first).unwrap();
            GlobalFree(first);
            let mut v = vec![];
            push(&mut v, image, BUDGET);
            push(&mut v, Entry::Text("synthetic".into()), BUDGET);
            let Entry::Image(p) = &*v[1] else { panic!() };
            let restored = pack(&p.dib).unwrap();
            let second = unpack(CF_DIB, restored).unwrap();
            GlobalFree(restored);
            push(&mut v, second, BUDGET);
            assert_eq!(v.len(), 2);
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let bmp = CreateBitmap(64, 32, 1, 32, std::ptr::null());
            let old = SelectObject(dc, bmp);
            v[0].row().preview.unwrap().draw(dc, 0, 16, 64, 32);
            let pixel = GetPixel(dc, 32, 16);
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            assert_eq!(pixel, 0x7f7f7f);
        }
    }

    #[test]
    fn oldest_items_are_released_at_budget() {
        let mut v = vec![];
        for s in ["a", "bb", "cc", "dd", "oversize"] { push(&mut v, Entry::Text(s.into()), 4); }
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].bytes(), 2);
    }

    #[test]
    fn history_keeps_newest_first_without_repeats() {
        let mut v = vec![];
        for s in ["a", "b", "a", " ", "c"] {
            push(&mut v, Entry::Text(s.to_string()), BUDGET);
        }
        let text = |e: &Rc<Entry>| if let Entry::Text(s) = &**e { s.clone() } else { panic!() };
        assert_eq!(v.iter().map(text).collect::<Vec<_>>(), ["c", "a", "b"]);
        for i in 0..40 {
            push(&mut v, Entry::Text(i.to_string()), BUDGET);
        }
        assert_eq!((v.len(), text(&v[0]).as_str()), (25, "39"));
        assert_eq!(super::label("x\n  y\tz"), "x y z");
        assert!(super::label(&"й".repeat(100)).ends_with('…'));
    }
}
