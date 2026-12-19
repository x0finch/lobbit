use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use lobbit_core::{FileContent, Inbox, Result};

/// Lands files in the inbox folder (the app's private Inbox folder on macOS).
pub struct FsInbox {
    dir: PathBuf,
}

impl FsInbox {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }
}

/// Turn a peer-supplied name like `photos/2026/a.jpg` into a safe relative path. Drops empty,
/// `.`, `..`, absolute and backslash components so the result always stays inside the inbox.
pub fn sanitize_relative_path(name: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in name.split('/') {
        let ok = !part.is_empty()
            && part != "."
            && part != ".."
            && !part.contains('\\')
            && !part.contains('\0')
            && Path::new(part)
                .components()
                .all(|c| matches!(c, Component::Normal(_)));
        if ok {
            out.push(part);
        }
    }
    if out.as_os_str().is_empty() {
        out.push("file");
    }
    out
}

/// `name.ext`, `name 2.ext`, `name 3.ext`, ... whichever does not exist yet.
fn unique(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    for n in 2.. {
        let name = match &ext {
            Some(ext) => format!("{stem} {n}.{ext}"),
            None => format!("{stem} {n}"),
        };
        let candidate = path.with_file_name(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            fs::copy(from, to)?;
            fs::remove_file(from)
        }
    }
}

fn context(e: io::Error, what: String) -> io::Error {
    io::Error::new(e.kind(), format!("{what}: {e}"))
}

#[cfg(target_os = "macos")]
const QUARANTINE: &str = "com.apple.quarantine";

/// Mark the file so macOS checks it on first open. Inside the App Sandbox the system adds the
/// mark itself to every file the app creates (`LSFileQuarantineEnabled`) and may refuse to let
/// the app write it, so an existing mark counts as success.
#[cfg(target_os = "macos")]
fn set_quarantine(path: &Path) -> io::Result<()> {
    match write_quarantine(path) {
        Ok(()) => Ok(()),
        Err(_) if matches!(xattr::get(path, QUARANTINE), Ok(Some(_))) => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(target_os = "macos")]
fn write_quarantine(path: &Path) -> io::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Flags 0x0081: downloaded by an app, needs user approval on first open.
    let value = format!("0081;{now:08x};Lobbit;");
    xattr::set(path, QUARANTINE, value.as_bytes())
}

#[cfg(not(target_os = "macos"))]
fn set_quarantine(_path: &Path) -> io::Result<()> {
    Ok(())
}

impl Inbox for FsInbox {
    fn land(&self, file: FileContent, quarantine: bool) -> Result<PathBuf> {
        let dest = unique(self.dir.join(sanitize_relative_path(&file.name)));
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| context(e, format!("cannot create {}", parent.display())))?;
        }
        move_file(&file.path, &dest)
            .map_err(|e| context(e, format!("cannot move the file to {}", dest.display())))?;
        if quarantine {
            if let Err(e) = set_quarantine(&dest) {
                // Leave the file where it was, so it stays in Pending and nothing unquarantined
                // is left in the inbox.
                let _ = move_file(&dest, &file.path);
                return Err(context(e, format!("cannot quarantine {}", dest.display())).into());
            }
        }
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_hostile_names() {
        assert_eq!(
            sanitize_relative_path("../../etc/passwd"),
            PathBuf::from("etc/passwd")
        );
        assert_eq!(sanitize_relative_path("/abs/x"), PathBuf::from("abs/x"));
        assert_eq!(sanitize_relative_path("a/./b"), PathBuf::from("a/b"));
        assert_eq!(sanitize_relative_path(".."), PathBuf::from("file"));
        assert_eq!(
            sanitize_relative_path("dir\\x/ok.txt"),
            PathBuf::from("ok.txt")
        );
    }

    #[test]
    fn lands_with_folders_and_unique_names() {
        let root = tempfile::tempdir().unwrap();
        let inbox = FsInbox::new(root.path().join("Lobbit"));
        for _ in 0..2 {
            let staged = root.path().join("staged");
            fs::write(&staged, b"x").unwrap();
            inbox
                .land(
                    FileContent {
                        name: "photos/a.jpg".into(),
                        size: 1,
                        path: staged,
                    },
                    false,
                )
                .unwrap();
        }
        assert!(root.path().join("Lobbit/photos/a.jpg").exists());
        assert!(root.path().join("Lobbit/photos/a 2.jpg").exists());
    }
}
