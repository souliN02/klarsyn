//! What there is to do when files are copied or moved into a folder: where each of them goes, and
//! what somebody has to be asked about first. Nothing in here changes a file.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use klarsyn_core::next_name;
use klarsyn_winfs::{FileError, Listed, Progress, as_written, details, is_same_drive, read_folder};
use rayon::prelude::*;

use crate::{actions::Answer, lists::Chosen};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Copy,
    /// On the same drive, where Windows does it in one step.
    Move,
    /// To another drive, so it is copied before the original goes.
    MoveByCopying,
}

/// A file, a link or a whole folder that gets a new place.
#[derive(Debug)]
pub struct Put {
    pub from: PathBuf,
    pub to: PathBuf,
    pub listed: Listed,
    pub way: Way,
}

/// There is something at the new place already, and the two can't be put together.
#[derive(Debug)]
pub struct Clash {
    pub put: Put,
    /// With its name as it is on the disk, which can have other capitals.
    pub old_path: PathBuf,
    pub old: Listed,
}

impl Clash {
    pub fn can_replace(&self) -> bool {
        self.put.listed.is_folder() == self.old.is_folder()
    }
}

/// The order of the three lists counts. A file that is going to be replaced can be one that is
/// copied as well, and a folder is only empty after everything else.
#[derive(Debug, Default)]
pub struct Plan {
    pub puts: Vec<Put>,
    /// Each with the path of the file that makes room for it.
    pub replacing: Vec<(Put, PathBuf)>,
    /// Folders to remove when nothing is left in them. What is in a folder comes before it.
    pub emptied: Vec<PathBuf>,
    /// These are in none of the lists until somebody has answered.
    pub clashes: VecDeque<Clash>,
    /// What can't be done, and why.
    pub failed: Vec<(PathBuf, FileError)>,
    names: Names,
}

/// How a folder that files come from lies to the one that they go to.
struct Source {
    is_target: bool,
    way: Way,
}

impl Plan {
    /// Fails when there is no such folder. After a stop it isn't complete.
    pub fn new(
        files: Vec<PathBuf>,
        into: &Path,
        is_move: bool,
        progress: &Progress,
    ) -> Result<Self, FileError> {
        if !fs::metadata(exactly(into))?.is_dir() {
            return Err(FileError::Gone);
        }
        let target = real(into);
        let mut plan = Self::default();
        let mut sources = HashMap::new();
        // Somebody waits for the rows to go, and the disk answers many questions at once
        let look = |from: PathBuf| match progress.is_stopped() {
            true => Err((from, FileError::Stopped)),
            false => match details(&from) {
                Ok(listed) => Ok((written(&from, &listed), listed)),
                Err(why) => Err((from, why.into())),
            },
        };
        let files: Vec<_> = files.into_par_iter().map(look).collect();
        for file in files {
            let (from, listed) = match file {
                Ok(file) => file,
                Err(failed) => {
                    plan.failed.push(failed);
                    continue;
                }
            };
            let source = sources
                .entry(from.parent().unwrap_or(&from).to_owned())
                .or_insert_with_key(|folder| Source::new(folder, into, &target, is_move));
            let put = Put {
                to: into.join(from.file_name().unwrap_or_default()),
                from,
                listed,
                way: source.way,
            };
            if !source.is_target {
                plan.add(put, &target, progress);
            } else if !is_move {
                plan.put_beside(put);
            }
        }
        plan.emptied.reverse();
        Ok(plan)
    }

    fn add(&mut self, put: Put, target: &Path, progress: &Progress) {
        if !is_real_folder(&put.listed) {
            self.place(put, &mut Vec::new());
            return;
        }
        let source = real(&put.from);
        if target.starts_with(&source) {
            self.failed.push((put.from, FileError::IntoItself));
            return;
        }
        let mut pairs = Vec::new();
        self.place(put, &mut pairs);
        while let Some(folder) = pairs.pop().filter(|_| !progress.is_stopped()) {
            if real(&folder.to).starts_with(&source) {
                self.failed.push((folder.from, FileError::IntoItself));
            } else {
                self.put_together(folder, &mut pairs);
            }
        }
    }

    /// When both are folders, what is in the new one goes into the old one. Those come in `pairs`.
    fn place(&mut self, mut put: Put, pairs: &mut Vec<Put>) {
        if !self.names.take(&put.to) {
            // Two files from different folders with the same name
            self.put_beside(put);
            return;
        }
        // When this fails for another reason than a free place, the engine finds that out as well
        let Ok(mut old) = details(&put.to) else {
            self.puts.push(put);
            return;
        };
        let old_path = written(&put.to, &old);
        if is_real_folder(&old) && is_real_folder(&put.listed) {
            put.to = old_path;
            pairs.push(put);
        } else {
            old.name = name_of(&old_path);
            self.clashes.push_back(Clash { put, old_path, old });
        }
    }

    fn put_together(&mut self, folder: Put, pairs: &mut Vec<Put>) {
        match read_folder(&folder.from) {
            Ok(items) => {
                for listed in items {
                    match listed {
                        Ok(listed) => {
                            let put = Put {
                                from: folder.from.join(&listed.name),
                                to: folder.to.join(&listed.name),
                                listed,
                                way: folder.way,
                            };
                            self.place(put, pairs);
                        }
                        Err(why) => self.failed.push((folder.from.clone(), why.into())),
                    }
                }
            }
            Err(why) => self.failed.push((folder.from.clone(), why.into())),
        }
        if folder.way != Way::Copy {
            self.emptied.push(folder.from);
        }
    }

    fn put_beside(&mut self, mut put: Put) {
        put.to = self.names.beside(&put.to, put.listed.is_folder());
        self.puts.push(put);
    }

    pub fn settle(&mut self, clash: Clash, answer: Answer) {
        match answer {
            Answer::Replace => self.replacing.push((clash.put, clash.old_path)),
            Answer::KeepBoth => self.put_beside(clash.put),
            Answer::Skip | Answer::GoOn => {}
        }
    }

    pub fn all_puts(&self) -> impl Iterator<Item = &Put> {
        let replacing = self.replacing.iter().map(|(put, _)| put);
        self.puts.iter().chain(replacing)
    }
}

impl Source {
    fn new(folder: &Path, into: &Path, target: &Path, is_move: bool) -> Self {
        let way = match is_move {
            false => Way::Copy,
            true if is_same_drive(folder, into) => Way::Move,
            true => Way::MoveByCopying,
        };
        Self {
            is_target: real(folder) == target,
            way,
        }
    }
}

/// The names that new files are going to have, so no two of them get the same.
#[derive(Debug, Default)]
pub struct Names(HashSet<String>);

impl Names {
    /// Says no when another new file has it.
    pub fn take(&mut self, path: &Path) -> bool {
        self.0.insert(path.to_string_lossy().to_lowercase())
    }

    pub fn has(&self, path: &Path) -> bool {
        self.0.contains(&path.to_string_lossy().to_lowercase())
    }

    /// The next free name after this one.
    pub fn beside(&mut self, path: &Path, is_folder: bool) -> PathBuf {
        let mut path = path.to_owned();
        loop {
            path.set_file_name(next_name(&name_of(&path), is_folder));
            if !is_there(&path) && self.take(&path) {
                return path;
            }
        }
    }
}

/// Every file once, and without what is in another one of them, because that goes along.
pub fn outermost(mut files: Vec<Chosen>) -> Vec<Chosen> {
    let mut all = HashSet::new();
    files.retain(|file| all.insert(file.path.clone()));
    files.retain(|file| {
        !file
            .path
            .ancestors()
            .skip(1)
            .any(|above| all.contains(above))
    });
    files
}

/// The name of a file, or the letter of a drive.
pub fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Also for a link that leads nowhere.
pub fn is_there(path: &Path) -> bool {
    details(path).is_ok()
}

fn is_real_folder(listed: &Listed) -> bool {
    listed.is_folder() && !listed.is_link
}

/// The form of a path that Windows takes as it is, for long paths and names such as `nul`.
pub fn exactly(path: &Path) -> PathBuf {
    let mut exact = OsString::from(r"\\?\");
    exact.push(path);
    exact.into()
}

/// The one path of a folder that can be reached in many ways: through links, with a short name, or
/// with other capitals. Some drives can't say it, and then the path stays as it is.
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(exactly(path)).unwrap_or_else(|_| path.to_owned())
}

/// The same path, with the name as it is written on the disk.
fn written(path: &Path, listed: &Listed) -> PathBuf {
    let real = match listed.is_link {
        // Following it would give the name of what it leads to
        true => as_written(path).unwrap_or_else(|_| path.to_owned()),
        false => real(path),
    };
    path.with_file_name(real.file_name().unwrap_or_default())
}
