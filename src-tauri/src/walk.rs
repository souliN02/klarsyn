//! Searching a folder that the service can't search: by going through it and everything under it.
//! The names are compared by the same code as in the service, so the answers are the same.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use klarsyn_core::{Details, Hits, Index, Query, ROOT};
use klarsyn_protocol::{Results, Row, State};
use klarsyn_winfs::{Listed, read_folder};
use rayon::prelude::*;
use serde::Serialize;
use tauri::async_runtime::spawn_blocking;

use crate::{folders::drive_with, list::seconds};

/// Later than this, a new search goes through the folder again.
const GOOD_FOR: Duration = Duration::from_secs(60);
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

/// The last walk. There is only one, because a big folder takes as much memory as a drive.
#[derive(Default)]
pub struct Walks(Mutex<Option<Arc<Walk>>>);

struct Walk {
    folder: PathBuf,
    start: Instant,
    /// How many names of the index are on the way to the folder, and not in it.
    above: usize,
    index: RwLock<Index>,
    closed: AtomicUsize,
    is_done: AtomicBool,
    /// The number of the last search and what it found, for whoever scrolls through it.
    found: Mutex<Option<(u64, Hits)>>,
}

impl Walks {
    /// Finds names in this folder, among everything that was seen so far. The first search starts
    /// the walk.
    pub fn search(&self, id: u64, folder: &Path, query: &Query, limit: usize) -> (Results, Walked) {
        let walk = self.walk(folder);
        // From before the search, so it never says more than was true for all of it
        let is_done = walk.is_done.load(Relaxed);
        let index = walk.index.read().unwrap_or_else(PoisonError::into_inner);
        let walked = Walked {
            names: index.len() - walk.above,
            closed: walk.closed.load(Relaxed),
        };
        let hits = klarsyn_core::search(&[&index], query, || false);
        let mut hits = hits.unwrap_or_default();
        let results = Results {
            total: hits.total(),
            in_system_folders: hits.in_system_folders(),
            state: match is_done {
                true => State::UpToDate,
                false => State::Building(0),
            },
            rows: rows(&index, &mut hits, 0, limit),
        };
        *lock(&walk.found) = Some((id, hits));
        (results, walked)
    }

    /// More rows of the search with this number, or nothing if it wasn't answered here.
    pub fn rows(&self, search: u64, start: usize, count: usize) -> Option<Vec<Option<Row>>> {
        let walk = lock(&self.0).clone()?;
        let index = walk.index.read().unwrap_or_else(PoisonError::into_inner);
        let mut found = lock(&walk.found);
        let (_, hits) = found.as_mut().filter(|(id, _)| *id == search)?;
        Some(rows(&index, hits, start, count))
    }

    /// Lets go of the memory when the service answers again.
    pub fn forget(&self) {
        *lock(&self.0) = None;
    }

    fn walk(&self, folder: &Path) -> Arc<Walk> {
        let mut last = lock(&self.0);
        let is_good = |walk: &&Arc<Walk>| {
            let is_done = walk.is_done.load(Relaxed);
            walk.folder == folder && (!is_done || walk.start.elapsed() < GOOD_FOR)
        };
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
            found: Mutex::default(),
        });
        let walker = walk.clone();
        spawn_blocking(move || walker.go());
        last.insert(walk).clone()
    }
}

/// Nothing is left half done when one of these is locked, so it is still good after a crash.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn rows(index: &Index, hits: &mut Hits, start: usize, count: usize) -> Vec<Option<Row>> {
    let rows = hits.rows(&[index], start..start.saturating_add(count));
    let rows = rows.unwrap_or_default().into_iter();
    let row = |row: klarsyn_core::Row| Row {
        path: row.path,
        is_folder: row.is_folder,
        size: row.details.size,
        modified: row.details.modified,
    };
    rows.map(|found| found.map(row)).collect()
}

impl Walk {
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
            // Another folder is searched by now, or the service is back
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
            let (results, _) = walks.search(1, folder, &query, 99);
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
        let query = Query::parse("ext:md");
        let (_, walked) = walks.search(7, &folder, &query, 0);
        assert_eq!((walked.names, walked.closed), (6, 0));
        assert_eq!(walks.rows(7, 0, 9).unwrap().len(), 1);
        assert_eq!(walks.rows(2, 0, 9), None);

        // The next minute it stays as it was, and after that it is done again
        fs::write(folder.join("budget new.txt"), "").unwrap();
        assert_eq!(find(&walks, &folder, "budget"), budget);
        let old = lock(&walks.0).take().unwrap();
        let old = Arc::into_inner(old).unwrap();
        *lock(&walks.0) = Some(Arc::new(Walk {
            start: Instant::now() - GOOD_FOR,
            ..old
        }));
        assert_eq!(find(&walks, &folder, "budget").len(), 4);
        // Another folder is another walk
        assert_eq!(find(&walks, &above, "outside"), ["budget outside.txt"]);
        walks.forget();
        assert_eq!(walks.rows(1, 0, 9), None);
    }
}
