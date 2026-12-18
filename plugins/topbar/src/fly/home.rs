//! Search-only home order: no mutation of Start pins or text-match scoring.
use super::*;

pub const RECENT: u8 = 0;
pub const CUSTOM: u8 = 1;
pub const NAME: u8 = 2;
thread_local! {
    pub static MODE: Cell<u8> = const { Cell::new(RECENT) };
    static LIST: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub fn active() -> bool { start10::SEARCH_PAGE.get() && QUERY.with_borrow(String::is_empty) }

pub fn title(mode: u8) -> &'static str {
    match mode {
        CUSTOM => t!("Мой список", "Custom", zh: "自定义", tw: "自訂"),
        NAME => t!("По имени", "Name", zh: "按名称", tw: "依名稱"),
        _ => t!("Недавние", "Recent", zh: "最近启动", tw: "最近啟動"),
    }
}

pub fn load() {
    let raw = std::fs::read_to_string(appdata_file("topbar-search-home.txt")).unwrap_or_default();
    let mut lines = raw.lines();
    MODE.set(lines.next().and_then(|s| s.parse().ok()).filter(|&n| n <= NAME).unwrap_or(RECENT));
    LIST.set(lines.filter(|s| winrust_common::search_home::valid(s)).map(str::to_owned).collect());
}

pub fn select(mode: u8) {
    MODE.set(mode);
    let raw = LIST.with_borrow(|list| format!("{mode}\n{}", list.join("\n")));
    let _ = std::fs::write(appdata_file("topbar-search-home.txt"), raw);
    SCROLL.set(0);
    SEL.set(0);
    OVER.set(None);
    FILTER_CACHE.set(None);
}

fn order(apps: &[AppEntry], preferred: &[String], only: bool) -> Vec<usize> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for path in preferred {
        if let Some(i) = apps.iter().position(|a| !a.is_group && a.path_str.eq_ignore_ascii_case(path)) && seen.insert(i) {
            out.push(i);
        }
    }
    if !only {
        let mut rest: Vec<_> = (0..apps.len()).filter(|i| !apps[*i].is_group && !apps[*i].loose && !seen.contains(i)).collect();
        rest.sort_by(|&a,&b| apps[a].sort_name().cmp(apps[b].sort_name()));
        out.extend(rest);
    }
    out
}

pub fn indices(apps: &mut Vec<AppEntry>) -> Vec<usize> {
    let mode = MODE.get();
    let paths = match mode {
        CUSTOM => LIST.with_borrow(Clone::clone),
        NAME => Vec::new(),
        _ => winrust_common::search_home::recent(),
    };
    for path in &paths {
        let p = std::path::Path::new(path);
        if !apps.iter().any(|a| a.path_str.eq_ignore_ascii_case(path)) && p.is_absolute()
            && matches!(p.components().next(), Some(std::path::Component::Prefix(s)) if matches!(s.kind(), std::path::Prefix::Disk(_)))
            && p.is_file() {
            let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            apps.push(AppEntry::new(name, wide(path), true));
        }
    }
    order(apps, &paths, mode == CUSTOM)
}

pub unsafe fn append(menu: HMENU, path: &str) {
    if !winrust_common::search_home::valid(path) { return; }
    let add = |cmd, label: &str| unsafe { AppendMenuW(menu, MF_STRING, cmd, wide(label).as_ptr()); };
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, null()); }
    LIST.with_borrow(|list| {
        if let Some(i) = list.iter().position(|p| p.eq_ignore_ascii_case(path)) {
            if i > 0 {
                add(12, t!("В начало", "Move to top", zh: "移至最前"));
                add(13, t!("Выше", "Move up", zh: "上移"));
            }
            if i + 1 < list.len() { add(14, t!("Ниже", "Move down", zh: "下移")); }
            add(11, t!("Убрать из списка", "Remove from custom list", zh: "从自定义列表移除"));
        } else {
            add(10, t!("В мой список", "Add to custom list", zh: "添加到自定义列表"));
        }
    });
}

fn edit(list: &mut Vec<String>, path: &str, cmd: i32) -> usize {
    if let Some(i) = list.iter().position(|p| p.eq_ignore_ascii_case(path)) {
        let to = match cmd {
            11 => { list.remove(i); return i.min(list.len().saturating_sub(1)); }
            12 => 0,
            13 => i.saturating_sub(1),
            14 => (i + 1).min(list.len() - 1),
            _ => return i,
        };
        let item = list.remove(i);
        list.insert(to, item);
        to
    } else if cmd == 10 {
        list.push(path.into());
        list.len() - 1
    } else { 0 }
}

pub fn change(path: &str, cmd: i32) {
    let i = LIST.with_borrow_mut(|list| edit(list, path, cmd));
    let old = SCROLL.get();
    select(CUSTOM);
    if active() {
        let i = i.min(filtered().len().saturating_sub(1));
        SEL.set(i);
        SCROLL.set(old.min(i).max((i + 1).saturating_sub(start_rows())).min(scroll_max()));
    }
    unsafe { InvalidateRect(FH.get(), null(), 0); }
}

#[test]
fn custom_order_and_recent_fallback_are_independent() {
    let mut v = Vec::new();
    for k in ["b", "a", "c", "a"] { edit(&mut v, k, 10); }
    assert_eq!(v, ["b","a","c"]);
    edit(&mut v, "c", 12);
    edit(&mut v, "b", 13);
    edit(&mut v, "a", 13);
    edit(&mut v, "b", 14);
    assert_eq!(v, ["a","b","c"]);
    edit(&mut v, "a", 11);
    let apps = ["a","c","b"].map(|name| AppEntry::new(name.into(), wide(name), false));
    assert_eq!(order(&apps, &v, true), [2,1]);
    assert_eq!(order(&apps, &v, false), [2,1,0]);
    assert_eq!(order(&apps, &[], false), [0,2,1]);
}
