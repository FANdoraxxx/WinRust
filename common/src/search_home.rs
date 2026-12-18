//! Per-user launch history, not a process watcher. Keep only application identifiers.
use std::{path::{Path, PathBuf}, fs};

const LIMIT: usize = 32;

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("rs-shell").join("recent-apps.txt"))
}

pub fn valid(key: &str) -> bool {
    let p = Path::new(key);
    !key.contains(['\r', '\n', '\0']) && (key.starts_with(r"shell:AppsFolder\")
        || (p.is_absolute() && p.extension().is_some_and(|ext| ["lnk","exe","cpl","msc"].iter().any(|s| ext.eq_ignore_ascii_case(s)))))
}

pub fn recent() -> Vec<String> {
    file().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default().lines()
        .filter(|s| valid(s)).take(LIMIT).map(str::to_owned).collect()
}

fn touch(list: &mut Vec<String>, key: &str) {
    list.retain(|p| !p.eq_ignore_ascii_case(key));
    list.insert(0, key.to_owned());
    list.truncate(LIMIT);
}

pub fn launched(key: &str) {
    if !valid(key) { return; }
    let Some(path) = file() else { return };
    let mut items = recent();
    if items.first().is_some_and(|x| x == key) { return; }
    touch(&mut items, key);
    if let Some(dir) = path.parent() { let _ = fs::create_dir_all(dir); }
    let _ = fs::write(path, items.join("\n"));
}

#[test]
fn recent_excludes_documents_and_deduplicates() {
    let mut v = Vec::new();
    for key in ["A", "B", "a"] { touch(&mut v, key); }
    assert_eq!(v, ["a", "B"]);
    for key in [r"C:\a.txt", "https://example.test/", "x.exe", "abc\np.exe"] { assert!(!valid(key)); }
    assert!(valid(r"shell:AppsFolder\program!app"));
    assert!(valid(r"C:\应用\foo.lnk"));
}
