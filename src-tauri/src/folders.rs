//! Windows shows some of its own folders under another name, such as "Dokumenter" for `Documents`.
//! The service only knows the real names, so the app looks through these folders itself.

use std::{fs, path::Path, time::UNIX_EPOCH};

use klarsyn_core::{Details, Index, Query, ROOT};
use klarsyn_protocol::Row;
use klarsyn_winfs::{ShownFolder, shown_folders};
use tauri::async_runtime::spawn_blocking;
use tokio::sync::OnceCell;

use crate::list::ShownNames;

pub struct Folders(Vec<Folder>);

struct Folder {
    row: Row,
    /// What Windows calls it on the screen.
    name: String,
    /// A drive with only this folder on it, once by the name on the screen and once by the real
    /// one. So the rules for what fits, and for what is a system folder, are those of the core.
    shown: Index,
    real: Index,
}

/// A drive that has nothing on it but the way to this folder.
pub fn drive_with(path: &Path) -> Index {
    let folder = Details {
        attributes: 0x10, // FILE_ATTRIBUTE_DIRECTORY
        ..Details::default()
    };
    let path = path.display().to_string();
    let mut names = path.trim_end_matches('\\').split('\\');
    let mut index = Index::new(names.next().unwrap_or_default());
    let mut parent = ROOT;
    for (depth, name) in names.enumerate() {
        let id = 1 << 48 | (100 + depth as u64);
        // An index with a few folders is never full
        let _ = index.add(id, parent, name, folder);
        parent = id;
    }
    index
}

impl Folder {
    fn new(ShownFolder { path, name }: ShownFolder) -> Self {
        let modified = fs::metadata(&path).and_then(|data| data.modified()).ok();
        let age = modified.and_then(|when| when.duration_since(UNIX_EPOCH).ok());
        Self {
            shown: drive_with(&path.with_file_name(&name)),
            real: drive_with(&path),
            row: Row {
                path: path.display().to_string(),
                is_folder: true,
                size: 0,
                modified: age.map_or(0, |age| age.as_secs() as u32),
            },
            name,
        }
    }

    /// Whether it belongs under the heading for system folders, or `None` when it doesn't fit.
    fn find(&self, index: &Index, query: &Query) -> Option<bool> {
        let deepest = index.names().last()?.id;
        let rows = index.search(query, usize::MAX).rows;
        let row = rows.iter().find(|row| row.id == deepest)?;
        Some(row.in_system_folder)
    }
}

/// Folders that only fit by the name on the screen.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Fitting {
    pub first: Vec<Row>,
    /// The ones that belong under the heading for system folders.
    pub last: Vec<Row>,
}

impl Folders {
    /// Windows can take a moment for this, so it is done once, when the app starts. Without them
    /// every file is still found by its real name.
    pub async fn load(folders: &OnceCell<Self>) -> &Self {
        let load = || async {
            let folders = spawn_blocking(shown_folders).await;
            Self::new(folders.map(Result::unwrap_or_default).unwrap_or_default())
        };
        folders.get_or_init(load).await
    }

    pub fn new(folders: Vec<ShownFolder>) -> Self {
        Self(folders.into_iter().map(Folder::new).collect())
    }

    /// What Windows calls this folder on the screen, if that isn't just its name.
    pub fn shown_name(&self, path: &str) -> Option<&str> {
        let mut all = self.0.iter();
        let folder = all.find(|folder| folder.row.path.eq_ignore_ascii_case(path));
        folder.map(|folder| &*folder.name)
    }

    /// The folders in this one that have another name on the screen.
    pub fn shown_in(&self, folder: &Path) -> ShownNames {
        let folder = folder.display().to_string();
        let names = self.0.iter().filter_map(|inner| {
            let (above, name) = inner.row.path.rsplit_once('\\')?;
            let is_here = above.eq_ignore_ascii_case(folder.trim_end_matches('\\'));
            is_here.then(|| (name.to_owned(), inner.name.clone()))
        });
        names.collect()
    }

    /// The ones that also fit by their real name are left out, because the service finds those.
    pub fn find(&self, query: &Query) -> Fitting {
        let mut fitting = Fitting::default();
        for folder in &self.0 {
            let Some(in_system_folder) = folder.find(&folder.shown, query) else {
                continue;
            };
            if folder.find(&folder.real, query).is_none() {
                let list = if in_system_folder {
                    &mut fitting.last
                } else {
                    &mut fitting.first
                };
                list.push(folder.row.clone());
            }
        }
        fitting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dokumenter_finds_documents() {
        let folder = |path: &str, name: &str| ShownFolder {
            path: path.into(),
            name: name.into(),
        };
        let folders = Folders::new(vec![
            folder(r"C:\Users\me\Documents", "Dokumenter"),
            folder(r"C:\Users\Public\Documents", "Offentlige dokumenter"),
            folder(r"C:\Users\me\Downloads", "Overførsler"),
            folder(r"C:\Users\me\AppData\Startup", "Start-up"),
        ]);
        let paths = |rows: Vec<Row>| -> Vec<String> {
            let paths = rows.into_iter().map(|row| row.path);
            paths.map(|path| path.replace(r"C:\Users\", "")).collect()
        };
        let find = |typed: &str| {
            let Fitting { first, last } = folders.find(&Query::parse(typed));
            (paths(first), paths(last))
        };
        let nothing = Vec::<String>::new;
        let both = || vec![r"me\Documents".to_owned(), r"Public\Documents".to_owned()];
        assert_eq!(find("Dokumenter"), (both(), nothing()));
        assert_eq!(find("doku kind:folder"), (both(), nothing()));
        assert_eq!(find("overforsler").0, [r"me\Downloads"]);
        assert_eq!(find("dokumenter not:offentlig").0, both()[..1]);
        assert_eq!(find("dokumenter in:Public").0, both()[1..]);
        assert_eq!(find(r"users\me\dok").0, both()[..1]);
        // The service finds these by their real name, or there is nothing to find
        for typed in ["do", "documents", "users", "ext:dok", "kind:file dok", ""] {
            assert_eq!(find(typed), (nothing(), nothing()), "typed: {typed}");
        }
        // By the same order as everything else: system folders come last, unless it is exactly that
        let start = vec![r"me\AppData\Startup".to_owned()];
        assert_eq!(find("start-"), (nothing(), start.clone()));
        assert_eq!(find("start-up"), (start, nothing()));

        let documents = folders.shown_name(r"c:\users\ME\documents");
        assert_eq!(documents, Some("Dokumenter"));
        assert_eq!(folders.shown_name(r"C:\Users\me"), None);
        let mine = folders.shown_in(Path::new(r"c:\users\ME"));
        assert_eq!((mine.len(), &*mine["Documents"]), (2, "Dokumenter"));
        assert!(folders.shown_in(Path::new(r"C:\")).is_empty());
    }
}
