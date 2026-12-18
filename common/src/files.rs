//! Only the file-system subset of Explorer's commands belongs to the replacement.
use std::path::{Path, PathBuf};

fn preference() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("rs-shell").join("file-manager.txt"))
}

fn valid_arke(path: &Path) -> bool {
    path.is_absolute() && matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        && path.file_name().is_some_and(|s| s.eq_ignore_ascii_case("arke.exe")) && path.is_file()
}

/// Local preference, never a command line or a change to the Windows folder verb.
pub fn arke() -> Option<PathBuf> {
    let path = PathBuf::from(std::fs::read_to_string(preference()?).ok()?.trim());
    valid_arke(&path).then_some(path)
}

pub fn choose_arke(path: Option<&Path>) -> bool {
    let Some(file) = preference() else { return false };
    if path.is_some_and(|p| !valid_arke(p)) { return false; }
    let Some(dir) = file.parent() else { return false };
    std::fs::create_dir_all(dir).is_ok()
        && std::fs::write(file, path.map_or_else(String::new, |p| p.to_string_lossy().into_owned())).is_ok()
}

pub fn bundled() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name("rust-explorer.exe");
    exe.is_file().then_some(exe)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Default,
    Directory(String),
    Select(String),
}

impl Target {
    pub fn directory(path: &str) -> Option<Self> {
        let path = path.trim().trim_matches('"');
        let path = std::path::absolute(path).ok()?;
        path.is_dir().then(|| Self::Directory(path.to_string_lossy().into_owned()))
    }

    pub fn explorer_args(args: &str) -> Option<Self> {
        let args = args.trim();
        if args.is_empty() {
            return Some(Self::Default);
        }
        if let Some((verb, target)) = args.split_once(',') {
            if verb.eq_ignore_ascii_case("/select") {
                let path = std::path::absolute(target.trim().trim_matches('"')).ok()?;
                return path.is_file().then(|| Self::Select(path.to_string_lossy().into_owned()));
            }
            if verb.eq_ignore_ascii_case("/e") || verb.eq_ignore_ascii_case("/n") {
                return Self::directory(target);
            }
        }
        Self::directory(args)
    }

    fn arke_folder(&self) -> Option<&Path> {
        match self {
            Self::Default => None,
            Self::Directory(dir) => Some(Path::new(dir)),
            Self::Select(file) => Path::new(file).parent(),
        }
    }

    pub fn external(&self) -> bool {
        let Some(exe) = arke() else { return false };
        match self.arke_folder() {
            None => crate::launch::executable_args(&exe, &[]),
            Some(dir) if dir.is_absolute() && dir.is_dir() => crate::launch::executable_args(&exe, &[&dir.to_string_lossy()]),
            _ => false,
        }
    }

    pub fn launch(&self, executable: &Path, new_window: bool) -> bool {
        if self.external() { return true; }
        let mut args = match self {
            Self::Default => vec![],
            Self::Directory(path) => vec![path.as_str()],
            Self::Select(path) => vec!["--select", path.as_str()],
        };
        if new_window {
            args.push("--new-window");
        }
        crate::launch::executable_args(executable, &args)
    }
}

pub fn windows_explorer(exe: &str) -> bool {
    exe.eq_ignore_ascii_case("explorer")
        || exe.eq_ignore_ascii_case("explorer.exe")
        || std::env::var("windir").is_ok_and(|dir| exe.eq_ignore_ascii_case(&format!(r"{dir}\explorer.exe")))
}

#[cfg(test)]
mod tests {
    use super::Target;

    #[test]
    fn arke_receives_folders_only() {
        let dir = std::path::Path::new(r"C:\a b\中文");
        assert_eq!(Target::Default.arke_folder(), None);
        assert_eq!(Target::Directory(dir.display().to_string()).arke_folder(), Some(dir));
        assert_eq!(Target::Select(dir.join("x.exe").display().to_string()).arke_folder(), Some(dir));
        assert!(!super::valid_arke(std::path::Path::new("arke.exe")));
        assert!(!super::valid_arke(&std::env::current_exe().unwrap()));
    }

    #[test]
    fn a_real_file_and_directory_are_supported_but_namespaces_stay_in_windows() {
        let dir = std::env::current_dir().unwrap();
        let file = dir.join("Cargo.toml");
        assert_eq!(Target::explorer_args(&format!("/select,\"{}\"", file.display())), Some(Target::Select(file.to_string_lossy().into())));
        assert_eq!(Target::explorer_args(&format!("/e,\"{}\"", dir.display())), Some(Target::Directory(dir.to_string_lossy().into())));
        for address in ["shell:MyComputerFolder", "shell:ControlPanelFolder", "ms-settings:", "/factory,{1234} -Embedding"] {
            assert_eq!(Target::explorer_args(address), None);
        }
    }
}
