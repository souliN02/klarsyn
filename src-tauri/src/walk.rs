//! Searching a folder that the service can't search: by going through it and everything under it.
//! The names are compared by the same code as in the service, so the answers are the same.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use klarsyn_core::{Details, Index, Query, ROOT};
use klarsyn_protocol::{Results, Row, State};
use klarsyn_winfs::{Listed, read_folder};
use rayon::prelude::*;
use serde::Serialize;
use tauri::async_runtime::spawn_blocking;

use crate::{folders::drive_with, list::seconds};

/// Later than this, a new search goes through the folder again.
pub const GOOD_FOR: Duration = Duration::from_secs(60);
/// How many folders are listed at the same time, before what is in them can be found.
const FOLDERS: usize = 256;

/// How far a walk through a folder has come.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Walked {
    pub names: usize,
    /// Folders that Windows doesn't open, so nobody knows what is in them.
    pub closed: usize,
}

/// The last walk. Whoever types more searches the same folder again. An older one is only kept by
/// the lists that show what it has found, because a big folder takes as much memory as a drive.
#[derive(Default)]
pub struct Walks(Mutex<Option<Arc<Walk>>>);

pub struct Walk {
    folder: PathBuf,
    start: Instant,
    /// How many names of the index are on the way to the folder, and not in it.
    above: usize,
    index: RwLock<Index>,
    closed: AtomicUsize,
    is_done: AtomicBool,
}

impl Walks {
    /// The walk through this folder. It has just begun if there was none, or if that was too long
    /// ago.
    pub fn through(&self, folder: &Path) -> Arc<Walk> {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let is_good = |walk: &&Arc<Walk>| walk.folder == folder && walk.is_good();
        if let Some(walk) = last.as_ref().filter(is_good) {
            return walk.clone();
        }
        let index = drive_with(folder);
        let walk = Arc::new(Walk {
            folder: folder.to_owned(),
            start: Instant::now(),
            above: index.len(),
            index: RwLock::new(index),
            closed: AtomicUsize::default(),
            is_done: AtomicBool::default(),
        });
        let walker = walk.clone();
        spawn_blocking(move || walker.go());
        last.insert(walk).clone()
    }

    /// Lets go of the memory when the service answers again.
    pub fn forget(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

impl Walk {
    pub fn is_good(&self) -> bool {
        !self.is_done.load(Relaxed) || self.start.elapsed() < GOOD_FOR
    }

    /// Finds names among everything that was seen so far, and gives back the best rows.
    pub fn search(&self, query: &Query, limit: usize) -> (Results, Walked) {
        // From before the search, so it never says more than was true for all of it
        let is_done = self.is_done.load(Relaxed);
        let index = self.index.read().unwrap_or_else(PoisonError::into_inner);
        let walked = Walked {
            names: index.len() - self.above,
            closed: self.closed.load(Relaxed),
        };
        let hits = klarsyn_core::search(&[&index], query, || false);
        let mut hits = hits.unwrap_or_default();
        let rows = hits.rows(&[&index], 0..limit).unwrap_or_default();
        let row = |row: klarsyn_core::Row| Row {
            path: row.path,
            is_folder: row.is_folder,
            size: row.details.size,
            modified: row.details.modified,
        };
        let results = Results {
            total: hits.total(),
            in_system_folders: hits.in_system_folders(),
            state: match is_done {
                true => State::UpToDate,
                false => State::Building(0),
            },
            rows: rows.into_iter().map(|found| found.map(row)).collect(),
        };
        (results, walked)
    }

    fn go(self: Arc<Self>) {
        let top = {
            let index = self.index.read().unwrap_or_else(PoisonError::into_inner);
            index.names().last().map_or(ROOT, |name| name.id)
        };
        let mut next = top + 1;
        let mut waiting = vec![(self.folder.clone(), top)];
        while !waiting.is_empty() {
            let batch = waiting.split_off(waiting.len().saturating_sub(FOLDERS));
            let listed: Vec<io::Result<Vec<Listed>>> = batch
                .par_iter()
                .map(|(folder, _)| read_folder(folder)?.collect())
                .collect();
            // Nobody looks at this folder any more, or the service is back
            if Arc::strong_count(&self) == 1 {
                return;
            }
            let mut index = self.index.write().unwrap_or_else(PoisonError::into_inner);
            for ((folder, id), files) in batch.iter().zip(listed) {
                let Ok(files) = files else {
                    self.closed.fetch_add(1, Relaxed);
                    continue;
                };
                for file in files {
                    let details = Details {
                        size: file.size,
                        modified: seconds(file.modified),
                        attributes: file.attributes,
                        old: false,
                    };
                    // Only a full index says no, and it can't be searched any further then
                    if index.add(next, *id, &file.name, details).is_err() {
                        return;
                    }
                    if file.is_folder() && !file.is_link {
                        waiting.push((folder.join(&file.name), next));
                    }
                    next += 1;
                }
            }
        }
        self.is_done.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, process::Command};

    use super::*;

    /// Searches until the walk is done, and gives back the paths under `folder`.
    fn find(walks: &Walks, folder: &Path, typed: &str) -> Vec<String> {
        let query = Query::parse(&format!("in:\"{}\" {typed}", folder.display()));
        let start = Instant::now();
        loop {
            let (results, _) = walks.through(folder).search(&query, 99);
            if results.state == State::UpToDate {
                assert_eq!(results.total, results.rows.len());
                let paths = results.rows.into_iter().flatten().map(|row| row.path);
                let above = folder.display().to_string() + "\\";
                let mut paths: Vec<String> = paths.map(|path| path.replace(&above, "")).collect();
                paths.sort();
                return paths;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[tokio::test]
    async fn everything_under_the_folder_is_found_and_nothing_else() {
        let above = std::env::temp_dir().join(r"klarsyn-sandbox\walk");
        let _ = fs::remove_dir_all(&above);
        let folder = above.join("Økonomi");
        fs::create_dir_all(folder.join(r"2026\Skat")).unwrap();
        for name in [
            r"Økonomi\Budget.xlsx",
            r"Økonomi\2026\budget-noter.md",
            r"Økonomi\2026\Skat\Årsopgørelse.pdf",
            r"budget outside.txt",
        ] {
            fs::write(above.join(name), "four").unwrap();
        }
        // It leads back up, and following it would never end
        let link = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(folder.join("budget loop"))
            .arg(&above)
            .output();
        assert!(link.unwrap().status.success());

        let walks = Walks::default();
        let budget = [r"2026\budget-noter.md", "Budget.xlsx", "budget loop"];
        assert_eq!(find(&walks, &folder, "budget"), budget);
        assert_eq!(
            find(&walks, &folder, "arsop"),
            [r"2026\Skat\Årsopgørelse.pdf"]
        );
        assert_eq!(find(&walks, &folder, "ext:md in:2026"), budget[..1]);
        assert_eq!(find(&walks, &folder, "okonomi"), [""; 0]);
        let first = walks.through(&folder);
        let (_, walked) = first.search(&Query::parse("ext:md"), 0);
        assert_eq!((walked.names, walked.closed), (6, 0));

        // The next minute it stays as it was, and after that it is done again
        fs::write(folder.join("budget new.txt"), "").unwrap();
        assert_eq!(find(&walks, &folder, "budget"), budget);
        drop(first);
        let old = walks.0.lock().unwrap().take().unwrap();
        let old = Arc::into_inner(old).unwrap();
        *walks.0.lock().unwrap() = Some(Arc::new(Walk {
            start: Instant::now() - GOOD_FOR,
            ..old
        }));
        assert_eq!(find(&walks, &folder, "budget").len(), 4);
        // Another folder is another walk. A list that shows the first one still has it
        let shown = walks.through(&folder);
        assert_eq!(find(&walks, &above, "outside"), ["budget outside.txt"]);
        assert!(shown.is_good() && Arc::strong_count(&shown) == 1);
        walks.forget();
        assert!(walks.0.lock().unwrap().is_none());
    }
}
