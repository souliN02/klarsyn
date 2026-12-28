//! The folders that are open. A slow drive may never keep the window waiting, so opening one gives
//! back what is there after a moment. The window asks again for the rest, and for later changes.

use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use klarsyn_winfs::{Listed, folder_date, read_folder};
use serde::Serialize;
use tauri::{State, async_runtime::spawn_blocking};
use tokio::{sync::OnceCell, time::timeout};

use crate::{
    commands::NotOpened,
    folders::Folders,
    list::{Arrangement, Entry, List, ShownNames},
};

/// How long the window waits for all of a folder. Nearly every folder is read long before that.
const PATIENCE: Duration = Duration::from_millis(100);
/// How many files are shown while the rest is still being read.
const FIRST_FILES: usize = 200;
/// Saving a file again doesn't change the date of its folder. So the folder is also read again
/// after this time, or later when that would take more than a fiftieth of the time.
const READ_AGAIN: Duration = Duration::from_secs(2);

/// What the window has to know about a list to draw it.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Overview {
    /// How many rows there are.
    pub rows: usize,
    /// How many files have no row, because they are hidden.
    pub left_out: usize,
    /// There are more files, and they come later.
    pub is_reading: bool,
    /// The highest id so far.
    pub newest: u32,
    /// The ids of rows that are gone since the last time.
    pub gone: Vec<u32>,
    /// The rows that the window asked about: where they are now, or nothing if they are gone.
    pub places: Vec<Option<usize>>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Opened {
    /// The number of the list, for every other question about it.
    pub list: u32,
    /// The row of the file that the window asked about.
    pub place: Option<usize>,
    pub overview: Overview,
}

#[derive(Default)]
pub struct Lists(Mutex<Numbered>);

#[derive(Default)]
struct Numbered {
    last: u32,
    open: HashMap<u32, Arc<Open>>,
}

/// One open folder.
struct Open {
    folder: PathBuf,
    now: Mutex<Now>,
}

struct Now {
    list: List,
    is_reading: bool,
    /// The date that the folder had when it was read. None when that failed.
    date: Option<u64>,
    read: Instant,
    took: Duration,
    /// Why the folder couldn't be read.
    problem: Option<io::Error>,
    /// Something is different since the window asked last, and these ids are gone.
    news: Option<Vec<u32>>,
}

/// Nothing is left half done when one of these is locked, so it is still good after a crash.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Open {
    fn new(folder: PathBuf, arrangement: Arrangement) -> Self {
        let now = Now {
            list: List::new(arrangement),
            is_reading: true,
            date: None,
            read: Instant::now(),
            took: Duration::ZERO,
            problem: None,
            news: None,
        };
        Self {
            folder,
            now: Mutex::new(now),
        }
    }

    /// Reads the folder, and takes over what is in it now.
    fn read(self: &Arc<Self>, shown: &ShownNames) {
        let start = Instant::now();
        let files = self.files(shown);
        let mut now = lock(&self.now);
        let mut different = now.is_reading;
        match files {
            Ok((date, files)) => {
                now.date = Some(date);
                now.update(files, shown);
            }
            Err(problem) => {
                now.date = None;
                now.problem = Some(problem);
                // When it can be read again, the window must hear about it
                different = true;
            }
        }
        if different {
            now.news.get_or_insert_default();
        }
        now.is_reading = false;
        now.took = start.elapsed();
        now.read = Instant::now();
    }

    fn files(self: &Arc<Self>, shown: &ShownNames) -> io::Result<(u64, Vec<Listed>)> {
        // From before the reading, so a file that is made meanwhile is noticed the next time
        let date = folder_date(&self.folder)?;
        let mut files = Vec::new();
        for file in read_folder(&self.folder)? {
            files.push(file?);
            if files.len() == FIRST_FILES {
                let mut now = lock(&self.now);
                if now.is_reading {
                    now.update(files.clone(), shown);
                }
            }
            // Only this reader still knows the list, so the window has left the folder
            if files.len() % 1000 == 0 && Arc::strong_count(self) == 1 {
                break;
            }
        }
        Ok((date, files))
    }

    fn may_be_different(&self) -> bool {
        let now = lock(&self.now);
        let is_old = now.read.elapsed() > READ_AGAIN.max(now.took * 50);
        let date = now.date;
        drop(now);
        is_old || date.is_none() || folder_date(&self.folder).ok() != date
    }

    /// Nothing when everything is as it was. Fails when the folder can't be read any more.
    fn check(
        self: &Arc<Self>,
        ids: &[u32],
        shown: &ShownNames,
    ) -> Result<Option<Overview>, NotOpened> {
        let is_reading = lock(&self.now).is_reading;
        if !is_reading && self.may_be_different() {
            self.read(shown);
        }
        let mut now = lock(&self.now);
        if let Some(problem) = now.problem.take() {
            return Err(problem.into());
        }
        let news = now.news.take();
        Ok(news.map(|gone| now.overview(gone, ids)))
    }

    fn arrange(&self, arrangement: Arrangement, ids: &[u32]) -> Overview {
        let mut now = lock(&self.now);
        let gone = now.list.arrange(arrangement);
        now.overview(gone, ids)
    }

    fn rows(&self, start: usize, count: usize) -> Vec<Entry> {
        lock(&self.now).list.rows(&self.folder, start, count)
    }
}

impl Now {
    fn update(&mut self, files: Vec<Listed>, shown: &ShownNames) {
        if let Some(gone) = self.list.update(files, shown) {
            self.news.get_or_insert_default().extend(gone);
        }
    }

    fn overview(&self, gone: Vec<u32>, ids: &[u32]) -> Overview {
        Overview {
            rows: self.list.len(),
            left_out: self.list.left_out(),
            is_reading: self.is_reading,
            newest: self.list.newest(),
            places: self.list.places(ids),
            gone,
        }
    }
}

impl Lists {
    fn get(&self, list: u32) -> Option<Arc<Open>> {
        lock(&self.0).open.get(&list).cloned()
    }

    /// Does something with a list on a worker thread, because a list can have a million files.
    /// Nothing comes back when it was closed.
    async fn with<T: Send + 'static>(
        &self,
        list: u32,
        work: impl FnOnce(&Arc<Open>) -> T + Send + 'static,
    ) -> Option<T> {
        let open = self.get(list)?;
        spawn_blocking(move || work(&open)).await.ok()
    }

    /// Opens a folder. `name` is a file or folder in it that the window wants to know the row of.
    async fn open(
        &self,
        folder: PathBuf,
        arrangement: Arrangement,
        name: Option<&str>,
        shown: ShownNames,
    ) -> Result<Opened, NotOpened> {
        let open = Arc::new(Open::new(folder, arrangement));
        let reader = open.clone();
        let reading = spawn_blocking(move || reader.read(&shown));
        // What isn't there by then is found by `check`
        let _ = timeout(PATIENCE, reading).await;

        let mut now = lock(&open.now);
        if let Some(problem) = now.problem.take() {
            return Err(problem.into());
        }
        // While it is still being read, the rest of it is news
        if !now.is_reading {
            now.news = None;
        }
        let place = name.and_then(|name| now.list.place_of(name));
        let overview = now.overview(Vec::new(), &[]);
        drop(now);
        let mut numbered = lock(&self.0);
        numbered.last += 1;
        let list = numbered.last;
        numbered.open.insert(list, open);
        Ok(Opened {
            list,
            place,
            overview,
        })
    }
}

#[tauri::command]
pub async fn open_folder(
    folder: PathBuf,
    arrangement: Arrangement,
    name: Option<String>,
    lists: State<'_, Lists>,
    folders: State<'_, OnceCell<Folders>>,
) -> Result<Opened, NotOpened> {
    let shown = folders.get().map(|folders| folders.shown_in(&folder));
    let shown = shown.unwrap_or_default();
    lists
        .open(folder, arrangement, name.as_deref(), shown)
        .await
}

/// Asked several times a second for the folder on the screen. Nothing when everything is as it was.
#[tauri::command]
pub async fn check_list(
    list: u32,
    ids: Vec<u32>,
    lists: State<'_, Lists>,
    folders: State<'_, OnceCell<Folders>>,
) -> Result<Option<Overview>, NotOpened> {
    let Some(open) = lists.get(list) else {
        return Ok(None);
    };
    let shown = folders.get().map(|folders| folders.shown_in(&open.folder));
    let check = move |open: &Arc<Open>| open.check(&ids, &shown.unwrap_or_default());
    lists.with(list, check).await.unwrap_or(Ok(None))
}

#[tauri::command]
pub async fn list_rows(
    list: u32,
    start: usize,
    count: usize,
    lists: State<'_, Lists>,
) -> Result<Vec<Entry>, ()> {
    let rows = lists.with(list, move |open| open.rows(start, count));
    Ok(rows.await.unwrap_or_default())
}

/// Sorts the list, and shows or hides the hidden files.
#[tauri::command]
pub async fn arrange_list(
    list: u32,
    arrangement: Arrangement,
    ids: Vec<u32>,
    lists: State<'_, Lists>,
) -> Result<Option<Overview>, ()> {
    let arranged = lists.with(list, move |open| open.arrange(arrangement, &ids));
    Ok(arranged.await)
}

/// The ids of the rows from one id to another, for a click with Shift.
#[tauri::command]
pub async fn ids_between(
    list: u32,
    from: u32,
    to: u32,
    lists: State<'_, Lists>,
) -> Result<Vec<u32>, ()> {
    let ids = lists.with(list, move |open| lock(&open.now).list.ids_between(from, to));
    Ok(ids.await.unwrap_or_default())
}

/// The next row from `start` on whose name starts with these letters.
#[tauri::command]
pub async fn row_starting_with(
    list: u32,
    letters: String,
    start: usize,
    lists: State<'_, Lists>,
) -> Result<Option<usize>, ()> {
    let find = move |open: &Arc<Open>| lock(&open.now).list.starting_with(&letters, start);
    Ok(lists.with(list, find).await.flatten())
}

#[tauri::command]
pub async fn close_list(list: u32, lists: State<'_, Lists>) -> Result<(), ()> {
    lock(&lists.0).open.remove(&list);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use super::*;

    fn sandbox(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join("klarsyn-sandbox").join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    async fn open(lists: &Lists, folder: &Path) -> Result<(u32, Overview), NotOpened> {
        let folder = folder.to_owned();
        let opened = lists.open(folder, Arrangement::default(), Some("b"), ShownNames::new());
        let Opened {
            list,
            place,
            overview,
        } = opened.await?;
        assert_eq!(place, (overview.rows > 1).then_some(1));
        Ok((list, overview))
    }

    fn check(lists: &Lists, list: u32, ids: &[u32]) -> Result<Option<Overview>, NotOpened> {
        lists.get(list).unwrap().check(ids, &ShownNames::new())
    }

    /// Asks until there is something new, as the window does.
    fn news(lists: &Lists, list: u32, ids: &[u32]) -> Overview {
        let start = Instant::now();
        loop {
            if let Some(news) = check(lists, list, ids).unwrap() {
                return news;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[tokio::test]
    async fn changes_from_outside_are_found() {
        let (lists, folder) = (Lists::default(), sandbox("lists-changes"));
        for name in ["a", "b"] {
            fs::write(folder.join(name), "").unwrap();
        }
        let (list, overview) = open(&lists, &folder).await.unwrap();
        let first = Overview {
            rows: 2,
            newest: 2,
            ..Overview::default()
        };
        assert_eq!(overview, first);
        assert_eq!(check(&lists, list, &[1, 2]).unwrap(), None);

        fs::write(folder.join("aa"), "").unwrap();
        fs::remove_file(folder.join("a")).unwrap();
        let found = news(&lists, list, &[1, 2]);
        assert_eq!((found.rows, found.newest, found.gone), (2, 3, vec![1]));
        assert_eq!(found.places, [None, Some(1)]);
        let rows = lists.get(list).unwrap().rows(0, 9).into_iter();
        let names: Vec<String> = rows.map(|row| row.item.name).collect();
        assert_eq!(names, ["aa", "b"]);

        // The date of the folder says nothing about this, so it takes a little longer
        fs::write(folder.join("aa"), "more").unwrap();
        assert!(news(&lists, list, &[]).gone.is_empty());
        assert_eq!(lists.get(list).unwrap().rows(0, 1)[0].item.size, 4);
    }

    #[tokio::test]
    async fn a_folder_can_go_away_and_come_back() {
        let (lists, folder) = (Lists::default(), sandbox("lists-gone"));
        let missing = open(&lists, &folder.join("missing")).await.unwrap_err();
        assert_eq!(missing, NotOpened::Gone);

        let (list, _) = open(&lists, &folder).await.unwrap();
        // An open folder may not be in the way of anybody
        let parent = folder.join("one");
        let inner = parent.join("two");
        fs::create_dir_all(&inner).unwrap();
        let (deep, _) = open(&lists, &inner).await.unwrap();
        fs::rename(&parent, folder.join("renamed")).unwrap();
        for _ in 0..2 {
            assert_eq!(check(&lists, deep, &[]), Err(NotOpened::Gone));
        }
        fs::rename(folder.join("renamed"), &parent).unwrap();
        // Nothing in it is different, but the window doesn't show it any more
        assert_eq!(news(&lists, deep, &[]).rows, 0);

        assert_eq!(news(&lists, list, &[]).rows, 1);
        fs::remove_dir_all(&folder).unwrap();
        assert!(check(&lists, list, &[]).is_err());
    }

    /// A folder that takes longer than anybody wants to wait.
    #[test]
    fn the_first_files_are_there_before_the_rest() {
        let folder = sandbox("lists-slow");
        for number in 0..300 {
            fs::write(folder.join(format!("{number}")), "").unwrap();
        }
        let slow = Arc::new(Open::new(folder.clone(), Arrangement::default()));
        let check = |ids: &[u32]| slow.check(ids, &ShownNames::new()).unwrap();
        assert_eq!(check(&[]), None);

        let mut files: Vec<Listed> = read_folder(&folder).unwrap().flatten().collect();
        files.truncate(FIRST_FILES);
        lock(&slow.now).update(files, &ShownNames::new());
        let first = check(&[1]).unwrap();
        assert!(first.is_reading && first.rows == FIRST_FILES);
        assert_eq!(check(&[]), None);

        slow.read(&ShownNames::new());
        let all = check(&[1]).unwrap();
        assert!(!all.is_reading && all.rows == 300 && all.places == first.places);
        assert_eq!(check(&[]), None);
    }
}
