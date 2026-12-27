//! The trust test: lists the whole drive the ordinary way, folder by folder, and compares it with
//! the index.

use std::{fs, io, path::PathBuf, thread, time::Duration};

use klarsyn_core::{Index, Name, ROOT};
use ntfs_reader::Journal;
use rayon::prelude::*;

use crate::drive::{Drive, Error};

/// How often a difference is looked at again, because the drive is in use while this runs.
const LOOKS: usize = 6;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// How many names were compared.
    pub names: usize,
    /// How many differences there were at first. Files that changed meanwhile are among them.
    pub looked_at_again: usize,
    /// On the drive, but not in the index.
    pub missing: Vec<String>,
    /// In the index, but not on the drive, or there twice.
    pub extra: Vec<String>,
    /// Folders that Windows doesn't open, so nobody can tell if the index is right about them.
    pub closed: Vec<String>,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty() && self.closed.is_empty()
    }
}

/// The names in the index, ordered by folder and then by name.
struct Contents<'a>(Vec<Name<'a>>);

impl<'a> Contents<'a> {
    fn new(index: &'a Index) -> Self {
        let mut names: Vec<Name> = index.names().collect();
        names.par_sort_unstable_by(|a, b| (a.parent, a.name).cmp(&(b.parent, b.name)));
        Self(names)
    }

    fn of(&self, folder: u64) -> &[Name<'a>] {
        let start = self.0.partition_point(|name| name.parent < folder);
        let length = self.0[start..].partition_point(|name| name.parent == folder);
        &self.0[start..start + length]
    }

    /// How often the index has this path, which must be 0 or 1, and whether it is a folder there.
    fn find(&self, path: &[String]) -> (usize, bool) {
        let mut folder = Some(ROOT);
        let mut found = (0, false);
        for name in path {
            let names = folder.map_or(&[][..], |folder| self.of(folder));
            let same = names.iter().filter(|known| known.name == name);
            let last = same.clone().next_back();
            found = (same.count(), last.is_some_and(|last| last.is_folder));
            folder = last.map(|last| last.id);
        }
        found
    }
}

/// A folder to compare. Its id is unknown when it isn't in the index.
struct Folder {
    /// The names on the way to it, without the drive.
    path: Vec<String>,
    id: Option<u64>,
}

#[derive(Default)]
struct Compared {
    names: usize,
    folders: Vec<Folder>,
    different: Vec<Vec<String>>,
    closed: Vec<Vec<String>>,
}

struct Listed {
    name: String,
    is_folder: bool,
    /// Links to other folders are not followed.
    is_real_folder: bool,
}

pub fn audit(drive: &Drive, log: &mut Journal) -> Result<Report, Error> {
    let mut report = Report::default();
    let mut different = Vec::new();
    let mut closed = Vec::new();
    {
        let index = drive.index();
        let contents = Contents::new(&index);
        // One level of folders after the other, each on all cores
        let mut level = vec![Folder {
            path: Vec::new(),
            id: Some(ROOT),
        }];
        while !level.is_empty() {
            let compared: Vec<Compared> = level
                .par_iter()
                .map(|folder| compare(drive, &contents, folder))
                .collect();
            level.clear();
            for part in compared {
                report.names += part.names;
                level.extend(part.folders);
                different.extend(part.different);
                closed.extend(part.closed);
            }
        }
    }

    report.looked_at_again = different.len();
    for _ in 0..LOOKS {
        if different.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(300));
        drive.catch_up(log)?;
        let index = drive.index();
        let contents = Contents::new(&index);
        different.retain(|path| {
            let (count, is_folder) = contents.find(path);
            let on_drive = fs::symlink_metadata(full_path(drive, path));
            match on_drive {
                Ok(found) => count != 1 || is_folder != is_folder_or_link(&found),
                Err(_) => count != 0,
            }
        });
    }

    let index = drive.index();
    let contents = Contents::new(&index);
    let shown = |path: &Vec<String>| format!("{}\\{}", drive.name(), path.join("\\"));
    for path in &different {
        let (count, _) = contents.find(path);
        let list = if count == 0 {
            &mut report.missing
        } else {
            &mut report.extra
        };
        list.push(shown(path));
    }
    // A folder that was just being deleted can't be opened either
    closed.retain(|path| match fs::read_dir(full_path(drive, path)) {
        Err(error) => error.kind() != io::ErrorKind::NotFound,
        Ok(_) => true,
    });
    report.closed = closed.iter().map(shown).collect();
    Ok(report)
}

fn compare(drive: &Drive, contents: &Contents, folder: &Folder) -> Compared {
    let mut result = Compared::default();
    let listed = match list(&full_path(drive, &folder.path)) {
        Ok(listed) => listed,
        // Gone, so everything the index has in it is a difference
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(_) => {
            result.closed.push(folder.path.clone());
            return result;
        }
    };
    let known = folder.id.map_or(&[][..], |id| contents.of(id));
    let path = |name: &str| [&folder.path[..], &[name.to_owned()]].concat();
    result.names = listed.len();

    for item in &listed {
        let start = known.partition_point(|name| *name.name < *item.name);
        let same = known[start..]
            .iter()
            .take_while(|name| name.name == item.name);
        let first = same.clone().next();
        if same.count() != 1 || first.is_some_and(|name| name.is_folder != item.is_folder) {
            result.different.push(path(&item.name));
        }
        if item.is_real_folder {
            result.folders.push(Folder {
                path: path(&item.name),
                id: first.map(|name| name.id),
            });
        }
    }
    for name in known {
        if listed
            .binary_search_by(|item| (*item.name).cmp(name.name))
            .is_err()
        {
            result.different.push(path(name.name));
            if name.is_folder {
                result.folders.push(Folder {
                    path: path(name.name),
                    id: Some(name.id),
                });
            }
        }
    }
    result
}

fn list(folder: &PathBuf) -> io::Result<Vec<Listed>> {
    let mut listed = Vec::new();
    for item in fs::read_dir(folder)? {
        let item = item?;
        listed.push(Listed {
            name: item.file_name().to_string_lossy().into_owned(),
            is_folder: is_folder_or_link(&item.metadata()?),
            is_real_folder: item.file_type()?.is_dir(),
        });
    }
    listed.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(listed)
}

/// The file table calls a link to a folder a folder too, and Rust's library doesn't.
fn is_folder_or_link(found: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    found.file_attributes() & 0x10 != 0
}

/// With `\\?\` in front, long paths and names such as `nul` work too.
fn full_path(drive: &Drive, path: &[String]) -> PathBuf {
    PathBuf::from(format!(r"\\?\{}\{}", drive.name(), path.join("\\")))
}
