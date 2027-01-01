//! What is going to be true on the disk, so lists can show it before it is.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use klarsyn_winfs::{Listed, clipboard, details};

use crate::{list::Named, walk};

/// A file that isn't there yet, or that is still being written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coming {
    pub path: PathBuf,
    pub listed: Listed,
}

/// The search service needs up to a second to notice that a file is gone.
const SERVICE_KNOWS_FOR: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Overlay(Mutex<Ahead>);

/// Everything that is ahead of the disk at one moment. Whoever reads a folder takes this first. A
/// job can end meanwhile, and its files would be back for a moment with what is known by then.
#[derive(Clone, Default)]
pub struct Ahead {
    number: u64,
    jobs: HashMap<u32, Arc<Changes>>,
    gone: Vec<Gone>,
    /// What was cut, and the number that the clipboard had then.
    cut: Option<(u32, Arc<Paths>)>,
}

/// In the form that `key` gives them.
type Paths = HashSet<String>;

/// What a job takes away and what it brings.
struct Changes {
    going: Paths,
    coming: HashMap<String, Listed>,
    /// Every folder that one of these is in, up to the drive.
    folders: Paths,
}

#[derive(Clone)]
struct Gone {
    since: Instant,
    paths: Arc<Paths>,
}

/// Windows doesn't care about capitals, and a folder can be open under another spelling.
// shortcut: in a folder where capitals do count, deleting `a` hides `A` too until the job ends. And a
// file that is reached in two ways, such as through a link, is two files here. Ask Windows when
// somebody has either of them
fn key(path: &Path) -> String {
    let path = path.display().to_string().to_lowercase();
    path.trim_end_matches('\\').to_owned()
}

fn keys(paths: Vec<PathBuf>) -> Paths {
    paths.iter().map(|path| key(path)).collect()
}

fn folders_of<'a>(paths: impl Iterator<Item = &'a String>) -> Paths {
    let mut folders = Paths::new();
    for path in paths {
        let mut at = &**path;
        while let Some((folder, _)) = at.rsplit_once('\\') {
            if folders.contains(folder) {
                break;
            }
            folders.insert(folder.to_owned());
            at = folder;
        }
    }
    folders
}

/// One of them is this path or a folder above it.
fn hold(paths: &Paths, key: &str) -> bool {
    let mut above = key.match_indices('\\').map(|(end, _)| &key[..end]);
    !paths.is_empty() && (paths.contains(key) || above.any(|folder| paths.contains(folder)))
}

impl Overlay {
    fn lock(&self) -> MutexGuard<'_, Ahead> {
        let mut now = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Nobody tells when another program puts something on the clipboard
        let is_over = |(number, _): &(u32, _)| *number != clipboard::number();
        if now.cut.as_ref().is_some_and(is_over) {
            now.cut = None;
            now.number += 1;
        }
        now.gone
            .retain(|gone| gone.since.elapsed() < walk::GOOD_FOR);
        now
    }

    fn change(&self) -> MutexGuard<'_, Ahead> {
        let mut now = self.lock();
        now.number += 1;
        now
    }

    /// What a job takes away and what it brings. It takes the place of what the job has said before.
    pub fn set(&self, job: u32, going: Vec<PathBuf>, coming: Vec<Coming>) {
        let coming = coming.into_iter().map(|Coming { path, mut listed }| {
            // A second copy can have the details of the first one, with another name
            if let Some(name) = path.file_name() {
                listed.name = name.to_string_lossy().into_owned();
            }
            (key(&path), listed)
        });
        let (going, coming) = (keys(going), coming.collect::<HashMap<_, _>>());
        let changes = Changes {
            folders: folders_of(going.iter().chain(coming.keys())),
            going,
            coming,
        };
        self.change().jobs.insert(job, Arc::new(changes));
    }

    /// The job has ended. These are really gone, which the search service needs a moment to notice.
    pub fn end(&self, job: u32, gone: Vec<PathBuf>) {
        let gone = Gone {
            since: Instant::now(),
            paths: Arc::new(keys(gone)),
        };
        let mut now = self.change();
        now.jobs.remove(&job);
        now.gone.push(gone);
    }

    /// These files were cut. They are pending until something else is on the clipboard. `number` is
    /// the one that the clipboard had right after they were put there.
    pub fn cut(&self, paths: Vec<PathBuf>, number: u32) {
        self.change().cut = Some((number, Arc::new(keys(paths))));
    }

    /// Another one after every change.
    pub fn number(&self) -> u64 {
        self.lock().number
    }

    pub fn now(&self) -> Ahead {
        self.lock().clone()
    }

    pub fn is_going(&self, path: &Path) -> bool {
        self.lock().is_going(&key(path))
    }

    /// Whether a job still has something to do in this folder, or puts something in this place.
    /// Whoever would take it away now takes the files that the job hasn't come to yet.
    pub fn is_busy(&self, path: &Path) -> bool {
        let (now, key) = (self.lock(), key(path));
        let is_at_it =
            |job: &Arc<Changes>| job.folders.contains(&key) || job.coming.contains_key(&key);
        now.jobs.values().any(is_at_it)
    }

    #[cfg(test)]
    pub fn is_pending(&self, path: &Path) -> bool {
        self.lock().is_pending(&key(path))
    }
}

impl Ahead {
    pub fn number(&self) -> u64 {
        self.number
    }

    fn coming(&self, key: &str) -> Option<&Listed> {
        self.jobs.values().find_map(|job| job.coming.get(key))
    }

    fn is_going(&self, key: &str) -> bool {
        self.jobs.values().any(|job| hold(&job.going, key))
    }

    fn is_pending(&self, key: &str) -> bool {
        let is_cut = |(_, paths): &(u32, Arc<Paths>)| paths.contains(key);
        self.coming(key).is_some() || self.cut.as_ref().is_some_and(is_cut)
    }

    /// The same name is still there when the job is done, such as that of a file that is replaced.
    /// After a rename that only changes capitals, the old one is not.
    fn comes_back(&self, key: &str, name: &str) -> bool {
        self.coming(key)
            .is_some_and(|new| name.ends_with(&new.name))
    }

    /// Marks what is in a folder, and gives back the files that are coming and aren't there yet.
    pub fn mark_folder(&self, folder: &Path, files: &mut [Named]) -> Vec<Listed> {
        if self.jobs.is_empty() && self.cut.is_none() {
            return Vec::new();
        }
        let folder = key(folder);
        let is_here = |path: &str| {
            path.rsplit_once('\\')
                .is_some_and(|(above, _)| above == folder)
        };
        let coming = self.jobs.values().flat_map(|job| &job.coming);
        // Always in the same order, so the list sees that nothing is different
        let mut missing: BTreeMap<&String, &Listed> =
            coming.filter(|(path, _)| is_here(path)).collect();
        let all_go = self.is_going(&folder);

        let mut key = folder + "\\";
        let start = key.len();
        for Named {
            listed,
            is_going,
            is_pending,
            ..
        } in files
        {
            key.truncate(start);
            key += &listed.name.to_lowercase();
            let goes = all_go || self.jobs.values().any(|job| job.going.contains(&key));
            *is_going = goes && !self.comes_back(&key, &listed.name);
            *is_pending = self.is_pending(&key);
            if !*is_going {
                missing.remove(&key);
            }
        }
        missing.into_values().cloned().collect()
    }

    /// Marks a result. `is_walked` says that the app has found it, which takes longer to notice that
    /// a file is gone than the service.
    pub fn mark_result(&self, file: &mut Named, is_walked: bool) {
        let path = &file.listed.name;
        let key = key(Path::new(path));
        let known_for = if is_walked {
            walk::GOOD_FOR
        } else {
            SERVICE_KNOWS_FOR
        };
        let is_gone = |gone: &Gone| hold(&gone.paths, &key) && gone.since.elapsed() < known_for;
        // Results can stay when nobody can be asked again, so one that was going only comes back when
        // it is there. That can also be another file with this name
        let may_be_gone = file.is_going || self.gone.iter().any(is_gone);
        let is_gone = || may_be_gone && details(Path::new(path)).is_err();
        file.is_going = self.is_going(&key) && !self.comes_back(&key, path) || is_gone();
        file.is_pending = self.is_pending(&key);
    }
}

#[cfg(test)]
impl Overlay {
    /// As if this much time has passed.
    pub fn wait(&self, time: Duration) {
        for gone in &mut self.lock().gone {
            gone.since -= time;
        }
    }

    /// As if something else is on the clipboard. Tests may not touch the real one.
    pub fn clipboard_changes(&self) {
        if let Some((number, _)) = &mut self.lock().cut {
            *number = number.wrapping_sub(1);
        }
    }
}
