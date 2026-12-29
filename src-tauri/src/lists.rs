//! The folders that are open, and the results of searches. A slow drive may never keep the window
//! waiting, so opening one gives back what is there after a moment. The window asks again for the
//! rest, and for later changes.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use klarsyn_protocol::State as IndexState;
use klarsyn_winfs::{Listed, folder_date, read_folder};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, async_runtime::spawn_blocking};
use tokio::{sync::OnceCell, time::timeout};

use crate::{
    commands::NotOpened,
    folders::Folders,
    list::{Arrangement, Column, Entry, List, Named, ShownNames, Sorting},
    search::{FIRST_ROWS, Finder, Found, Outcome, Search},
};

/// How long the window waits for all of a folder. Nearly every folder is read long before that.
const PATIENCE: Duration = Duration::from_millis(100);
/// How many files are shown while the rest is still being read.
const FIRST_FILES: usize = 200;
/// Saving a file again doesn't change the date of its folder. So the folder is also read again
/// after this time, or later when that would take more than a fiftieth of the time.
const READ_AGAIN: Duration = Duration::from_secs(2);
/// Nothing tells that there are other results by now, so the search is done again after this time,
/// or later by the same rule.
const SEARCH_AGAIN: Duration = Duration::from_secs(1);

const BEST_FIRST: Sorting = Sorting {
    by: Column::Best,
    descending: false,
};

/// What the window has to know about a list to draw it.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Overview {
    /// How many rows there are. For a search also the ones that haven't come yet.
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
    /// Only for the results of a search.
    pub found: Option<Found>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Opened {
    /// The number of the list, for every other question about it.
    pub list: u32,
    /// The row of the file that the window asked about.
    pub place: Option<usize>,
    pub overview: Overview,
    /// The first rows of a search, so whoever is typing doesn't wait for another question.
    pub rows: Vec<Entry>,
}

#[derive(Default)]
pub struct Lists(Mutex<Numbered>);

#[derive(Default)]
struct Numbered {
    last: u32,
    open: HashMap<u32, Arc<Open>>,
}

/// One open list.
struct Open {
    source: Source,
    now: Mutex<Now>,
}

enum Source {
    Folder(PathBuf),
    Search(Search),
}

struct Now {
    list: List,
    /// The way the window wants to have the list.
    arrangement: Arrangement,
    found: Option<Found>,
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
    fn new(source: Source, arrangement: Arrangement) -> Self {
        let now = Now {
            list: List::new(arrangement),
            arrangement,
            found: None,
            is_reading: true,
            date: None,
            read: Instant::now(),
            took: Duration::ZERO,
            problem: None,
            news: None,
        };
        Self {
            source,
            now: Mutex::new(now),
        }
    }

    /// Only whoever reads this list still knows it, so the window has closed it.
    fn is_closed(self: &Arc<Self>) -> bool {
        Arc::strong_count(self) == 1
    }

    /// Reads the folder, and takes over what is in it now.
    fn read_folder(self: &Arc<Self>, folder: &Path, shown: &ShownNames) {
        let start = Instant::now();
        let files = self.files(folder, shown);
        let mut now = lock(&self.now);
        let mut different = now.is_reading;
        match files {
            Ok((date, files)) => {
                now.date = Some(date);
                now.update(files);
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

    fn files(self: &Arc<Self>, folder: &Path, shown: &ShownNames) -> io::Result<(u64, Vec<Named>)> {
        // From before the reading, so a file that is made meanwhile is noticed the next time
        let date = folder_date(folder)?;
        let mut files = Vec::new();
        for file in read_folder(folder)? {
            files.push(named(file?, shown));
            if files.len() == FIRST_FILES {
                let mut now = lock(&self.now);
                if now.is_reading {
                    now.update(files.clone());
                }
            }
            if files.len() % 1000 == 0 && self.is_closed() {
                break;
            }
        }
        Ok((date, files))
    }

    /// Searches again, and takes over all rows that there are now.
    fn search_again(
        &self,
        search: &Search,
        finder: &Finder,
        folders: Option<&Folders>,
        is_wanted: impl Fn() -> bool,
    ) {
        let start = Instant::now();
        let is_good = lock(&self.now).is_good();
        let outcome = search.all(finder, folders, is_good, is_wanted);
        let mut now = lock(&self.now);
        if let Some(outcome) = outcome {
            now.take(outcome);
        }
        now.took = start.elapsed();
        now.read = Instant::now();
    }

    /// Looks at what is there now.
    fn read(self: &Arc<Self>, finder: &Finder, folders: Option<&Folders>) {
        match &self.source {
            Source::Folder(folder) => {
                let shown = folders.map(|folders| folders.shown_in(folder));
                self.read_folder(folder, &shown.unwrap_or_default());
            }
            Source::Search(search) => {
                self.search_again(search, finder, folders, || !self.is_closed());
            }
        }
    }

    fn may_be_different(&self) -> bool {
        let now = lock(&self.now);
        let is_older_than = |time: Duration| now.read.elapsed() > time.max(now.took * 50);
        match &self.source {
            Source::Search(_) => now.is_reading || is_older_than(SEARCH_AGAIN),
            // Somebody is reading it already
            Source::Folder(_) if now.is_reading => false,
            Source::Folder(_) if is_older_than(READ_AGAIN) => true,
            Source::Folder(folder) => {
                let date = now.date;
                drop(now);
                date.is_none() || folder_date(folder).ok() != date
            }
        }
    }

    /// Nothing when everything is as it was. Fails when the folder can't be read any more.
    fn check(
        self: &Arc<Self>,
        ids: &[u32],
        finder: &Finder,
        folders: Option<&Folders>,
    ) -> Result<Option<Overview>, NotOpened> {
        if self.may_be_different() {
            self.read(finder, folders);
        }
        let mut now = lock(&self.now);
        if let Some(problem) = now.problem.take() {
            return Err(problem.into());
        }
        let news = now.news.take();
        Ok(news.map(|gone| now.overview(gone, ids)))
    }

    fn arrange(
        self: &Arc<Self>,
        arrangement: Arrangement,
        ids: &[u32],
        finder: &Finder,
        folders: Option<&Folders>,
    ) -> Overview {
        // Only the best results are there at first, and the largest of those isn't the largest
        if matches!(self.source, Source::Search(_)) && lock(&self.now).is_reading {
            self.read(finder, folders);
        }
        let mut now = lock(&self.now);
        now.arrangement = arrangement;
        now.arrange();
        let gone = now.news.take().unwrap_or_default();
        now.overview(gone, ids)
    }

    fn rows(&self, start: usize, count: usize) -> Vec<Entry> {
        let rows = |folder| lock(&self.now).list.rows(folder, start, count);
        match &self.source {
            Source::Folder(folder) => rows(folder),
            Source::Search(search) => {
                let mut rows = rows(Path::new("")); // a result has its whole path
                search.mark(&mut rows);
                rows
            }
        }
    }
}

fn named(listed: Listed, shown: &ShownNames) -> Named {
    Named {
        shown: shown.get(&listed.name).cloned(),
        listed,
        in_system_folder: false,
    }
}

impl Now {
    fn update(&mut self, files: Vec<Named>) {
        if let Some(gone) = self.list.update(files) {
            self.news.get_or_insert_default().extend(gone);
        }
    }

    fn arrange(&mut self) {
        let mut arrangement = self.arrangement;
        if self.is_cut() {
            // The largest of the best results isn't the largest of all
            arrangement.sorting = BEST_FIRST;
        }
        let gone = self.list.arrange(arrangement);
        self.news.get_or_insert_default().extend(gone);
    }

    fn is_cut(&self) -> bool {
        self.found.as_ref().is_some_and(|found| found.is_cut)
    }

    fn take(&mut self, outcome: Outcome) {
        let Outcome {
            found,
            files,
            is_first,
        } = outcome;
        if self.is_reading || self.found.as_ref() != Some(&found) {
            self.news.get_or_insert_default();
        }
        let was_cut = self.is_cut();
        self.found = Some(found);
        self.is_reading = is_first;
        self.update(files);
        if self.is_cut() != was_cut {
            self.arrange();
        }
    }

    /// The results can stay as they are when the service has stopped.
    fn is_good(&self) -> bool {
        let is_complete =
            |found: &Found| found.walked.is_none() || found.state == IndexState::UpToDate;
        !self.is_reading && self.list.len() > 0 && self.found.as_ref().is_some_and(is_complete)
    }

    fn overview(&self, gone: Vec<u32>, ids: &[u32]) -> Overview {
        let found = self.found.as_ref().filter(|_| self.is_reading);
        Overview {
            rows: found.map_or(self.list.len(), Found::rows),
            left_out: self.list.left_out(),
            is_reading: self.is_reading,
            newest: self.list.newest(),
            places: self.list.places(ids),
            found: self.found.clone(),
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
        let open = Arc::new(Open::new(Source::Folder(folder.clone()), arrangement));
        let reader = open.clone();
        let reading = spawn_blocking(move || reader.read_folder(&folder, &shown));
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
        Ok(Opened {
            list: self.add(open),
            place,
            overview,
            rows: Vec::new(),
        })
    }

    /// Shows the first results at once. `path` is a file that the window wants to know the row of.
    /// Nothing comes back when something newer was typed.
    fn search(
        &self,
        search: Search,
        id: u64,
        sorting: Sorting,
        path: Option<&str>,
        finder: &Finder,
        folders: Option<&Folders>,
    ) -> Option<Opened> {
        let outcome = search.first(finder, folders, id)?;
        let arrangement = Arrangement {
            sorting,
            folders_first: false,
            hidden_files: true,
        };
        let open = Open::new(Source::Search(search), arrangement);
        lock(&open.now).take(outcome);
        let needs_all = path.is_some() || sorting != BEST_FIRST;
        if needs_all
            && lock(&open.now).is_reading
            && let Source::Search(search) = &open.source
        {
            open.search_again(search, finder, folders, || finder.is_newest(id));
        }
        let mut now = lock(&open.now);
        now.news = None;
        let place = path.and_then(|path| now.list.place_of(path));
        let overview = now.overview(Vec::new(), &[]);
        drop(now);
        let rows = open.rows(0, FIRST_ROWS);
        Some(Opened {
            list: self.add(Arc::new(open)),
            place,
            overview,
            rows,
        })
    }

    /// Gives the list its number.
    fn add(&self, open: Arc<Open>) -> u32 {
        let mut numbered = lock(&self.0);
        numbered.last += 1;
        let list = numbered.last;
        numbered.open.insert(list, open);
        list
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

/// Finds names, everywhere or only in this folder and under it. `id` goes up with every search, and
/// nothing comes back when a newer one was sent. Without the service only the folder is searched.
#[tauri::command]
pub async fn open_search(
    id: u64,
    query: String,
    folder: PathBuf,
    everywhere: bool,
    sorting: Sorting,
    path: Option<String>,
    app: AppHandle,
) -> Result<Option<Opened>, ()> {
    let open = move || {
        let search = Search::new(query, &folder, everywhere);
        let (finder, folders) = (app.state::<Finder>(), app.state::<OnceCell<Folders>>());
        let lists = app.state::<Lists>();
        lists.search(search, id, sorting, path.as_deref(), &finder, folders.get())
    };
    spawn_blocking(open).await.map_err(|_| ())
}

/// Asked several times a second for the lists on the screen. Nothing when everything is as it was.
#[tauri::command]
pub async fn check_list(
    list: u32,
    ids: Vec<u32>,
    app: AppHandle,
    lists: State<'_, Lists>,
) -> Result<Option<Overview>, NotOpened> {
    let check = move |open: &Arc<Open>| {
        let (finder, folders) = (app.state::<Finder>(), app.state::<OnceCell<Folders>>());
        open.check(&ids, &finder, folders.get())
    };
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
    app: AppHandle,
    lists: State<'_, Lists>,
) -> Result<Option<Overview>, ()> {
    let arrange = move |open: &Arc<Open>| {
        let (finder, folders) = (app.state::<Finder>(), app.state::<OnceCell<Folders>>());
        open.arrange(arrangement, &ids, &finder, folders.get())
    };
    Ok(lists.with(list, arrange).await)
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
    use std::fs;

    use klarsyn_protocol::State as IndexState;
    use klarsyn_winfs::ShownFolder;

    use super::*;
    use crate::stand_in::{StandIn, row};

    fn sandbox(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join("klarsyn-sandbox").join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// Nobody to ask, which is how it is while the service isn't running.
    fn nobody() -> Finder {
        Finder::new(r"\\.\pipe\klarsyn-test-nobody", false)
    }

    async fn open(lists: &Lists, folder: &Path) -> Result<(u32, Overview), NotOpened> {
        let folder = folder.to_owned();
        let opened = lists.open(folder, Arrangement::default(), Some("b"), ShownNames::new());
        let Opened {
            list,
            place,
            overview,
            ..
        } = opened.await?;
        assert_eq!(place, (overview.rows > 1).then_some(1));
        Ok((list, overview))
    }

    fn check(lists: &Lists, list: u32, ids: &[u32]) -> Result<Option<Overview>, NotOpened> {
        lists.get(list).unwrap().check(ids, &nobody(), None)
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
        let source = Source::Folder(folder.clone());
        let slow = Arc::new(Open::new(source, Arrangement::default()));
        let check = |ids: &[u32]| slow.check(ids, &nobody(), None).unwrap();
        assert_eq!(check(&[]), None);

        let shown = ShownNames::new();
        let files = read_folder(&folder).unwrap().flatten();
        let first = files.take(FIRST_FILES).map(|file| named(file, &shown));
        lock(&slow.now).update(first.collect());
        let first = check(&[1]).unwrap();
        assert!(first.is_reading && first.rows == FIRST_FILES);
        assert_eq!(check(&[]), None);

        slow.read_folder(&folder, &shown);
        let all = check(&[1]).unwrap();
        assert!(!all.is_reading && all.rows == 300 && all.places == first.places);
        assert_eq!(check(&[]), None);
    }

    /// A window that searches for names.
    struct Window {
        lists: Lists,
        finder: Finder,
        folders: Folders,
        folder: PathBuf,
        everywhere: bool,
        searches: u64,
    }

    impl Window {
        fn new(service: &StandIn) -> Self {
            Self {
                lists: Lists::default(),
                finder: Finder::new(&service.pipe, false),
                folders: Folders::new(Vec::new()),
                folder: PathBuf::from(r"C:\Users"),
                everywhere: true,
                searches: 0,
            }
        }

        fn search(&mut self, typed: &str, sorting: Sorting, path: Option<&str>) -> Opened {
            self.searches += 1;
            let search = Search::new(typed.into(), &self.folder, self.everywhere);
            let (finder, folders) = (&self.finder, Some(&self.folders));
            let opened = self
                .lists
                .search(search, self.searches, sorting, path, finder, folders);
            opened.unwrap()
        }

        fn check(&self, list: u32, ids: &[u32]) -> Option<Overview> {
            let open = self.lists.get(list).unwrap();
            open.check(ids, &self.finder, Some(&self.folders)).unwrap()
        }

        /// The names in a folder, after the app has gone through all of it.
        fn walk(&mut self, typed: &str) -> Vec<String> {
            let opened = self.search(typed, BEST_FIRST, None);
            let mut found = opened.overview.found.unwrap();
            let start = Instant::now();
            while found.state != IndexState::UpToDate {
                assert!(start.elapsed() < Duration::from_secs(5));
                let news = self.check_later(opened.list, &[]);
                found = news.and_then(|news| news.found).unwrap_or(found);
            }
            assert!(found.walked.is_some());
            self.names(opened.list, 0, 99)
        }

        /// The same after as much time that it looks again.
        fn check_later(&self, list: u32, ids: &[u32]) -> Option<Overview> {
            let open = self.lists.get(list).unwrap();
            lock(&open.now).read -= Duration::from_secs(60);
            self.check(list, ids)
        }

        fn names(&self, list: u32, start: usize, count: usize) -> Vec<String> {
            let rows = self.lists.get(list).unwrap().rows(start, count);
            rows.into_iter().map(|row| row.item.name).collect()
        }
    }

    const LARGEST: Sorting = Sorting {
        by: Column::Size,
        descending: true,
    };

    fn many(count: u64) -> Vec<klarsyn_protocol::Row> {
        let rows = (0..count).map(|number| row(&format!(r"C:\Users\file {number}"), number));
        rows.collect()
    }

    #[test]
    fn whoever_types_gets_the_first_results_and_the_list_all_of_them() {
        let service = StandIn::start("lists-all", many(1234));
        let mut window = Window::new(&service);
        let opened = window.search("file", BEST_FIRST, None);
        let overview = opened.overview;
        assert_eq!((opened.rows.len(), opened.place), (FIRST_ROWS, None));
        // The window knows at once how long the list gets
        assert_eq!((overview.rows, overview.is_reading), (1234, true));
        assert_eq!(opened.rows[7].item.path, r"C:\Users\file 7");
        assert_eq!(opened.rows[7].item.marks, [(0, 4)]);

        let all = window.check(opened.list, &[8]).unwrap();
        assert_eq!((all.rows, all.is_reading), (1234, false));
        assert_eq!((all.places, all.gone), (vec![Some(7)], vec![]));
        assert_eq!(
            window.names(opened.list, 1232, 9),
            ["file 1232", "file 1233"]
        );
        assert_eq!(window.check(opened.list, &[]), None);
        assert_eq!(window.check_later(opened.list, &[]), None);

        // The largest one isn't among the first rows
        let opened = window.search("file", BEST_FIRST, None);
        let open = window.lists.get(opened.list).unwrap();
        let by_size = Arrangement {
            sorting: LARGEST,
            ..Arrangement::default()
        };
        open.arrange(by_size, &[], &window.finder, None);
        assert_eq!(window.names(opened.list, 0, 1), ["file 1233"]);
        let sorted = window.search("file", LARGEST, None);
        assert_eq!(sorted.rows[0].item.name, "file 1233");
        assert!(!sorted.overview.is_reading);

        // Whoever comes back finds the file again that they left
        let path = r"C:\Users\file 1000";
        assert_eq!(
            window.search("file", BEST_FIRST, Some(path)).place,
            Some(1000)
        );
    }

    #[test]
    fn results_follow_what_happens_on_the_drive() {
        let names = [r"C:\Users\b.txt", r"C:\Users\a.txt", r"C:\Windows\c.txt"];
        let service = StandIn::start("lists-live", names.map(|name| row(name, 1)).to_vec());
        let mut window = Window::new(&service);
        let list = window.search(".txt", BEST_FIRST, None).list;
        assert_eq!(window.check_later(list, &[]), None);

        service.change(|rows| {
            rows.remove(1);
            rows.insert(0, row(r"C:\Users\new.txt", 1));
        });
        assert_eq!(window.check(list, &[]), None); // not before a second has passed
        let news = window.check_later(list, &[1]).unwrap();
        let found = news.found.unwrap();
        assert_eq!(
            (news.rows, news.gone, news.places),
            (3, vec![2], vec![Some(1)])
        );
        assert_eq!((found.total, found.in_system_folders), (3, 1));
        assert_eq!(window.names(list, 0, 9), ["new.txt", "b.txt", "c.txt"]);

        // How complete the index is counts as news too
        service.set_state(IndexState::CatchingUp(7));
        let news = window.check_later(list, &[]).unwrap();
        assert_eq!(news.found.unwrap().state, IndexState::CatchingUp(7));
        service.set_state(IndexState::UpToDate);
        assert!(window.check_later(list, &[]).is_some());

        // And a file that somebody makes after nothing was found
        let list = window.search("later", BEST_FIRST, None).list;
        assert_eq!(window.check_later(list, &[]), None);
        service.change(|rows| rows.push(row(r"C:\Users\later", 1)));
        assert_eq!(window.check_later(list, &[]).unwrap().rows, 1);
    }

    #[test]
    fn with_too_many_results_only_the_best_have_a_row() {
        let service = StandIn::start("lists-cut", many(100_001));
        let mut window = Window::new(&service);
        let opened = window.search("file", BEST_FIRST, None);
        let is_cut = |overview: &Overview| overview.found.as_ref().unwrap().is_cut;
        assert_eq!(
            (opened.overview.rows, is_cut(&opened.overview)),
            (10_000, true)
        );
        let all = window.check(opened.list, &[]).unwrap();
        assert_eq!(
            (all.rows, all.is_reading, is_cut(&all)),
            (10_000, false, true)
        );
        assert_eq!(all.found.unwrap().total, 100_001);

        // They can only be sorted when all of them are here
        let list = window.search("file", LARGEST, None).list;
        assert_eq!(window.names(list, 0, 1), ["file 0"]);
        service.change(|rows| rows.truncate(100_000));
        let fewer = window.check_later(list, &[]).unwrap();
        assert_eq!((fewer.rows, is_cut(&fewer)), (100_000, false));
        assert_eq!(window.names(list, 0, 1), ["file 99999"]);
    }

    #[test]
    fn without_the_service_the_folder_is_searched_until_it_is_back() {
        let folder = sandbox("lists-walk");
        fs::write(folder.join("here.txt"), "").unwrap();
        let far = row(r"C:\far away.txt", 1);
        let service = StandIn::start("lists-walk", vec![far.clone(), row(r"C:\one.txt", 1)]);
        let mut window = Window::new(&service);
        window.folder = folder;
        let before = window.search(".txt", BEST_FIRST, None).list;
        drop(service);
        // Still the right answer to what was typed
        assert_eq!(window.check_later(before, &[]), None);
        assert_eq!(window.names(before, 0, 9), ["far away.txt", "one.txt"]);

        assert_eq!(window.walk(".txt"), ["here.txt"]);
        let list = window.search(".txt", BEST_FIRST, None).list;
        let _service = StandIn::start("lists-walk", vec![far]);
        let back = window.check_later(list, &[]).unwrap();
        assert_eq!(back.found.unwrap().walked, None);
        assert_eq!(window.names(list, 0, 9), ["far away.txt"]);
    }

    #[test]
    fn what_the_service_cannot_know_is_looked_for_in_the_folder() {
        let folder = sandbox("lists-unknown");
        fs::write(folder.join("here.txt"), "").unwrap();
        let service = StandIn::start("lists-unknown", vec![row(r"X:\there.txt", 1)]);
        let mut window = Window::new(&service);
        window.folder = folder;
        // Longer than the service allows
        let long = format!(".txt{}", " ".repeat(600));
        assert_eq!(window.walk(&long), ["here.txt"]);
        // It has no name at all from this drive, as with a USB stick
        window.everywhere = false;
        assert_eq!(window.walk(".txt"), ["here.txt"]);
        // From here on it knows the drive, and that it has no such file
        service.change(|rows| rows.push(row(r"C:\other", 1)));
        let found = window.search(".txt", BEST_FIRST, None).overview.found;
        let found = found.unwrap();
        assert_eq!((found.total, found.walked), (0, None));
    }

    #[test]
    fn folders_are_also_found_by_what_windows_calls_them() {
        let names = [r"C:\Users\Dokumenter 2025\", r"C:\Windows\Dokumenter\"];
        let service = StandIn::start("lists-names", names.map(|name| row(name, 0)).to_vec());
        let mut window = Window::new(&service);
        let folder = |path: &str, name: &str| ShownFolder {
            path: path.into(),
            name: name.into(),
        };
        window.folders = Folders::new(vec![
            folder(r"C:\Users\me\Documents", "Dokumenter"),
            folder(r"C:\Windows\Documents", "Dokumenter i systemet"),
        ]);
        let opened = window.search("Dokumenter", BEST_FIRST, None);
        let found = opened.overview.found.unwrap();
        assert_eq!((found.total, found.in_system_folders), (4, 2));
        let rows = opened
            .rows
            .iter()
            .map(|row| (&*row.item.name, &*row.item.path));
        let expected = [
            ("Dokumenter", r"C:\Users\me\Documents"),
            ("Dokumenter 2025", r"C:\Users\Dokumenter 2025"),
            ("Dokumenter", r"C:\Windows\Dokumenter"),
            ("Dokumenter i systemet", r"C:\Windows\Documents"),
        ];
        assert_eq!(rows.collect::<Vec<_>>(), expected);
    }
}
