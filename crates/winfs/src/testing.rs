//! What tests need to work with real files. The tests in `tests/` use this file too, so it only
//! calls the standard library.
#![allow(dead_code, clippy::unwrap_used)]

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    ops::Deref,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

/// A folder that goes away at the end of the test. When the test fails it stays, to look at.
pub struct Folder(PathBuf);

/// An empty folder in the only place where tests may write.
pub fn sandbox(name: &str) -> Folder {
    empty(std::env::temp_dir().join("klarsyn-sandbox").join(name))
}

pub fn empty(path: PathBuf) -> Folder {
    let _ = fs::remove_dir_all(long(&path));
    fs::create_dir_all(long(&path)).unwrap();
    Folder(path)
}

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Folder {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // A program that a test has started can still be running for a moment
        for _ in 0..50 {
            if thread::panicking() || fs::remove_dir_all(long(&self.0)).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// The same path without short names, which the way to the sandbox can have.
pub fn long_name(path: &Path) -> PathBuf {
    let path = text(&path.canonicalize().unwrap());
    path.trim_start_matches(r"\\?\").into()
}

/// Takes long paths and odd names as they are.
pub fn long(path: &Path) -> PathBuf {
    PathBuf::from(format!(r"\\?\{}", path.display()))
}

/// Makes the folder too when it isn't there.
pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(long(path.parent().unwrap())).unwrap();
    fs::write(long(path), text).unwrap();
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(long(path)).unwrap()
}

pub fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(long(path)).is_ok()
}

pub fn junction(link: &Path, to: &Path) {
    run("cmd", &["/d", "/c", "mklink", "/J", &text(link), &text(to)]);
}

/// Opens a file the way a program does that lets others read it, but not delete it.
pub fn hold(path: &Path) -> File {
    let read = 1;
    OpenOptions::new()
        .read(true)
        .share_mode(read)
        .open(long(path))
        .unwrap()
}

pub fn set_attributes(path: &Path, attributes: &[&str]) {
    run("attrib", &[attributes, &[&text(path)]].concat());
}

/// Everybody may read what is in this folder, and what comes into it.
pub fn share(folder: &Path) {
    run("icacls", &[&text(folder), "/grant", "*S-1-1-0:(OI)(CI)R"]);
}

pub fn is_shared(path: &Path) -> bool {
    // It names the files that it finds, but not every letter comes through
    let found = run("icacls", &[&text(path), "/findsid", "*S-1-1-0"]);
    found.contains(&text(path.parent().unwrap()))
}

pub fn run(program: &str, arguments: &[&str]) -> String {
    let done = Command::new(program).args(arguments).output().unwrap();
    let said = String::from_utf8_lossy(&done.stdout).into_owned();
    assert!(done.status.success(), "{program} {arguments:?}: {said}");
    said
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// Everything in a folder: what is in the files, where the links lead to, and the attributes.
/// Nothing in it is followed.
pub fn tree(folder: &Path) -> BTreeMap<PathBuf, String> {
    let mut all = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(next) = folders.pop() {
        for item in fs::read_dir(long(&next)).unwrap() {
            let item = item.unwrap();
            let (path, data) = (next.join(item.file_name()), item.metadata().unwrap());
            let what = if data.is_symlink() {
                format!("link to {}", fs::read_link(item.path()).unwrap().display())
            } else if data.is_dir() {
                folders.push(path.clone());
                "folder".into()
            } else {
                format!("{:?}", fs::read(item.path()).unwrap())
            };
            // Windows marks new files for the next backup, and that says nothing about a copy
            let attributes = data.file_attributes() & !0x20;
            let name = path.strip_prefix(folder).unwrap().to_owned();
            all.insert(name, format!("{attributes:#x} {what}"));
        }
    }
    all
}

/// Takes its files out of the Recycle Bin at the end of a test, also when the test fails. That
/// includes the note that Windows keeps about each of them.
#[derive(Default)]
pub struct CleanBin(pub Vec<PathBuf>);

impl Drop for CleanBin {
    fn drop(&mut self) {
        for place in &self.0 {
            let name = place.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with("$R"), "{name}");
            let _ = fs::remove_dir_all(long(place));
            let _ = fs::remove_dir(long(place));
            let _ = fs::remove_file(long(place));
            let _ = fs::remove_file(place.with_file_name(name.replacen("$R", "$I", 1)));
        }
    }
}
