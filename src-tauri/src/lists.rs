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
use rayon::prelude::*;
use serde::Serialize;
use tauri::{AppHandle, Manager, State, async_runtime::spawn_blocking};
use tokio::{sync::OnceCell, time::timeout};

use crate::{
    actions::Rows,
    commands::NotOpened,
    folders::Folders,
    list::{Arrangement, Column, Entry, List, Named, ShownNames, Sorting},
    overlay::{Ahead, Overlay},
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

/// A file behind a selected row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    pub path: PathBuf,
    /// It is a result, and Windows or some program keeps its own files there.
    pub in_system_folder: bool,
}

#[derive(Default)]
pub struct Lists {
    numbered: Mutex<Numbered>,
    /// What the jobs are doing. Every list shows that before it is true on the disk.
    pub overlay: Arc<Overlay>,
}

#[derive(Default)]
struct Numbered {
    last: u32,
    open: HashMap<u32, Arc<Open>>,
}

/// One open list.
struct Open {
    source: Source,
    overlay: Arc<Overlay>,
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
    /// The number of the overlay that the list shows.
    overlay: u64,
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
    fn new(source: Source, arrangement: Arrangement, overlay: Arc<Overlay>) -> Self {
        let now = Now {
            list: List::new(arrangement),
            arrangement,
            found: None,
            is_reading: true,
            date: None,
            read: Instant::now(),
            took: Duration::ZERO,
            overlay: 0,
            problem: None,
            news: None,
        };
        Self {
            source,
            overlay,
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
        let ahead = self.overlay.now();
        let files = self.files(folder, shown, &ahead);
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
        now.overlay = ahead.number();
        now.took = start.elapsed();
        now.read = Instant::now();
    }

    fn files(
        self: &Arc<Self>,
        folder: &Path,
        shown: &ShownNames,
        ahead: &Ahead,
    ) -> io::Result<(u64, Vec<Named>)> {
        // From before the reading, so a file that is made meanwhile is noticed the next time
        let date = folder_date(folder)?;
        let mut files = Vec::new();
        for file in read_folder(folder)? {
            files.push(named(file?, shown));
            if files.len() == FIRST_FILES {
                let mut now = lock(&self.now);
                if now.is_reading {
                    now.update(with_coming(files.clone(), folder, shown, ahead));
                }
            }
            if files.len() % 1000 == 0 && self.is_closed() {
                break;
            }
        }
        Ok((date, with_coming(files, folder, shown, ahead)))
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
        let ahead = self.overlay.now();
        let is_good = lock(&self.now).is_good();
        let outcome = search.all(finder, folders, is_good, is_wanted);
        let outcome = outcome.map(|outcome| marked(outcome, &ahead));
        let mut now = lock(&self.now);
        match outcome {
            Some(outcome) => now.take(outcome, &ahead),
            None => now.mark(&ahead),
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
            Source::Search(search) if self.is_due() => {
                self.search_again(search, finder, folders, || !self.is_closed());
            }
            // Only a job has said something, and nobody has to wait for the service to see that
            Source::Search(_) => lock(&self.now).mark(&self.overlay.now()),
        }
    }

    /// The last time was too long ago to go on with it.
    fn is_due(&self) -> bool {
        let now = lock(&self.now);
        let is_older_than = |time: Duration| now.read.elapsed() > time.max(now.took * 50);
        match &self.source {
            Source::Search(_) => now.is_reading || is_older_than(SEARCH_AGAIN),
            Source::Folder(_) => is_older_than(READ_AGAIN),
        }
    }

    fn may_be_different(&self) -> bool {
        let (is_reading, overlay, date) = {
            let now = lock(&self.now);
            (now.is_reading, now.overlay, now.date)
        };
        match &self.source {
            // Somebody is reading it already
            Source::Folder(_) if is_reading => false,
            _ if overlay != self.overlay.number() || self.is_due() => true,
            Source::Folder(folder) => date.is_none() || folder_date(folder).ok() != date,
            Source::Search(_) => false,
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

    /// Where the names of the files are. A result has its whole path.
    fn folder(&self) -> &Path {
        match &self.source {
            Source::Folder(folder) => folder,
            Source::Search(_) => Path::new(""),
        }
    }

    fn rows(&self, start: usize, count: usize) -> Vec<Entry> {
        let rows = lock(&self.now).list.rows(self.folder(), start, count);
        self.marked(rows)
    }

    fn chosen_rows(&self, rows: &Rows, most: usize) -> Vec<Entry> {
        let chosen = lock(&self.now).list.chosen_rows(self.folder(), rows, most);
        self.marked(chosen)
    }

    /// Shows why each of these was found.
    fn marked(&self, mut rows: Vec<Entry>) -> Vec<Entry> {
        if let Source::Search(search) = &self.source {
            search.mark(&mut rows);
        }
        rows
    }
}

fn named(listed: Listed, shown: &ShownNames) -> Named {
    Named {
        shown: shown.get(&listed.name).cloned(),
        listed,
        in_system_folder: false,
        is_going: false,
        is_pending: false,
    }
}

/// What is in the folder, and what is going to be in it.
fn with_coming(
    mut files: Vec<Named>,
    folder: &Path,
    shown: &ShownNames,
    ahead: &Ahead,
) -> Vec<Named> {
    let missing = ahead.mark_folder(folder, &mut files).into_iter();
    files.extend(missing.map(|listed| Named {
        is_pending: true,
        ..named(listed, shown)
    }));
    files
}

fn marked(mut outcome: Outcome, ahead: &Ahead) -> Outcome {
    let is_walked = outcome.found.walked.is_some();
    let files = outcome.files.par_iter_mut();
    files.for_each(|file| ahead.mark_result(file, is_walked));
    outcome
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

    /// Shows what the jobs say by now, with the results that are here.
    // shortcut: the list is locked while the disk is asked about deleted results, which takes 0.3 s
    // for 20,000 in one folder. Ask before locking it when somebody sees rows come late
    fn mark(&mut self, ahead: &Ahead) {
        let is_walked = self
            .found
            .as_ref()
            .is_some_and(|found| found.walked.is_some());
        let gone = self.list.mark(|file| ahead.mark_result(file, is_walked));
        if let Some(gone) = gone {
            self.news.get_or_insert_default().extend(gone);
        }
        self.overlay = ahead.number();
    }

    /// Takes over what a search has found, after that was `marked`.
    fn take(&mut self, outcome: Outcome, ahead: &Ahead) {
        self.overlay = ahead.number();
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
        let found = self.found.clone().map(|mut found| {
            // What goes away doesn't count any more
            for file in self.list.going() {
                found.total -= 1;
                found.in_system_folders -= usize::from(file.in_system_folder);
            }
            found
        });
        let all = found.as_ref().filter(|_| self.is_reading);
        Overview {
            rows: all.map_or(self.list.len(), Found::rows),
            left_out: self.list.left_out(),
            is_reading: self.is_reading,
            newest: self.list.newest(),
            places: self.list.places(ids),
            found,
            gone,
        }
    }
}

impl Lists {
    fn get(&self, list: u32) -> Option<Arc<Open>> {
        lock(&self.numbered).open.get(&list).cloned()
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
        let source = Source::Folder(folder.clone());
        let open = Arc::new(Open::new(source, arrangement, self.overlay.clone()));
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
        let ahead = self.overlay.now();
        let outcome = marked(search.first(finder, folders, id)?, &ahead);
        let arrangement = Arrangement {
            sorting,
            folders_first: false,
            hidden_files: true,
        };
        let open = Open::new(Source::Search(search), arrangement, self.overlay.clone());
        lock(&open.now).take(outcome, &ahead);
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

    /// The files behind the selected rows, from top to bottom. Rows that are gone are left out.
    pub fn chosen(&self, rows: &Rows) -> Vec<Chosen> {
        let Some(open) = self.get(rows.list) else {
            return Vec::new();
        };
        lock(&open.now).list.chosen(open.folder(), rows)
    }

    /// Gives the list its number.
    fn add(&self, open: Arc<Open>) -> u32 {
        let mut numbered = lock(&self.numbered);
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

/// The ids and the rows of all files with these real names, from top to bottom. Results in different
/// folders can have the same one. Files without a row are left out.
#[tauri::command]
pub async fn find_rows(
    list: u32,
    names: Vec<String>,
    lists: State<'_, Lists>,
) -> Result<Vec<(u32, usize)>, ()> {
    let rows = lists.with(list, move |open| lock(&open.now).list.find(&names));
    Ok(rows.await.unwrap_or_default())
}

/// The first of the selected rows from top to bottom, and at most this many.
#[tauri::command]
pub async fn chosen_rows(
    rows: Rows,
    most: usize,
    lists: State<'_, Lists>,
) -> Result<Vec<Entry>, ()> {
    let chosen = lists.with(rows.list, move |open| open.chosen_rows(&rows, most));
    Ok(chosen.await.unwrap_or_default())
}

#[tauri::command]
pub async fn close_list(list: u32, lists: State<'_, Lists>) -> Result<(), ()> {
    lock(&lists.numbered).open.remove(&list);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::atomic::{AtomicU32, Ordering::Relaxed},
    };

    use klarsyn_protocol::State as IndexState;
    use klarsyn_winfs::ShownFolder;

    use super::*;
    use crate::{
        actions::AllBut,
        overlay::Coming,
        stand_in::{StandIn, row},
        testing::long_name,
    };

    /// By its real path, because the app finds files by that. On GitHub's machine the way to it has a
    /// short name.
    fn sandbox(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join("klarsyn-sandbox").join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        long_name(&folder)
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

    /// The id of every row, its name, and whether it is pending.
    fn rows(lists: &Lists, list: u32) -> Vec<(u32, String, bool)> {
        let rows = lists.get(list).unwrap().rows(0, 99).into_iter();
        rows.map(|row| (row.id, row.item.name, row.is_pending))
            .collect()
    }

    fn pending(id: u32, name: &str) -> (u32, String, bool) {
        (id, name.into(), true)
    }

    fn there(id: u32, name: &str) -> (u32, String, bool) {
        (id, name.into(), false)
    }

    fn coming(path: PathBuf) -> Coming {
        let listed = Listed {
            name: "the one it is a copy of".into(),
            attributes: 0,
            is_link: false,
            size: 7,
            modified: 0,
        };
        Coming { path, listed }
    }

    #[tokio::test]
    async fn a_row_is_gone_before_its_file_is() {
        let (lists, folder) = (Lists::default(), sandbox("lists-going"));
        for name in ["a", "b"] {
            fs::write(folder.join(name), name).unwrap();
        }
        let (list, _) = open(&lists, &folder).await.unwrap();
        // Nobody waits for the disk to see this
        lists.overlay.set(1, vec![folder.join("a")], vec![]);
        let news = check(&lists, list, &[]).unwrap().unwrap();
        assert_eq!((news.rows, news.left_out, news.gone), (1, 0, vec![1]));
        assert_eq!(rows(&lists, list), [there(2, "b")]);
        assert_eq!(check(&lists, list, &[]).unwrap(), None);
        // Or the folder would be read again at every look, as long as the job goes on
        assert!(!lists.get(list).unwrap().may_be_different());

        // It wasn't deleted after all. The new id keeps it from being selected without being seen
        lists.overlay.end(1, vec![]);
        assert_eq!(check(&lists, list, &[]).unwrap().unwrap().rows, 2);
        assert_eq!(rows(&lists, list), [there(3, "a"), there(2, "b")]);
        assert_eq!(fs::read(folder.join("a")).unwrap(), b"a");

        // A folder takes everything in it along, also when it was opened under another spelling
        let parent = folder.parent().unwrap().to_owned();
        let other = PathBuf::from(folder.display().to_string().to_uppercase());
        let (other, _) = open(&lists, &other).await.unwrap();
        lists.overlay.set(2, vec![parent], vec![]);
        for list in [list, other] {
            assert_eq!(check(&lists, list, &[]).unwrap().unwrap().rows, 0);
        }
        lists.overlay.set(2, vec![], vec![]);
        assert_eq!(check(&lists, list, &[]).unwrap().unwrap().rows, 2);
    }

    #[tokio::test]
    async fn a_file_has_a_row_before_it_is_there() {
        let (lists, folder) = (Lists::default(), sandbox("lists-coming"));
        fs::write(folder.join("a"), "").unwrap();
        let (list, _) = open(&lists, &folder).await.unwrap();
        let check = || check(&lists, list, &[]).unwrap();

        let new = ["b", "c", r"inner\d"].map(|name| coming(folder.join(name)));
        lists.overlay.set(1, vec![], new.to_vec());
        assert_eq!(check().unwrap().rows, 3);
        let all = [there(1, "a"), pending(2, "b"), pending(3, "c")];
        assert_eq!(rows(&lists, list), all);
        let size = || lists.get(list).unwrap().rows(1, 1)[0].item.size;
        assert_eq!((size(), check()), (7, None));

        // It is still being written
        fs::write(folder.join("b"), "four").unwrap();
        news(&lists, list, &[]);
        assert_eq!((rows(&lists, list), size()), (all.to_vec(), 4));

        // One is done, and the other one never came
        lists.overlay.end(1, vec![]);
        assert_eq!(check().unwrap().gone, [3]);
        assert_eq!(rows(&lists, list), [there(1, "a"), there(2, "b")]);

        // A file that is replaced keeps its row. One that only gets other capitals has a new name
        let (a, b) = (folder.join("a"), folder.join("b"));
        let new = vec![coming(a.clone()), coming(folder.join("B"))];
        let replace = || {
            lists
                .overlay
                .set(2, vec![a.clone(), b.clone()], new.clone())
        };
        replace();
        check().unwrap();
        assert_eq!(rows(&lists, list), [pending(1, "a"), pending(4, "B")]);
        // The folder is read again, and nothing is different
        replace();
        assert_eq!(check(), None);
        fs::rename(b, folder.join("B")).unwrap();
        check();
        assert_eq!(rows(&lists, list), [pending(1, "a"), pending(4, "B")]);
        lists.overlay.end(2, vec![]);
        check().unwrap();
        assert_eq!(rows(&lists, list), [there(1, "a"), there(4, "B")]);
    }

    /// Its path ends with a `\`, and no other one does.
    #[test]
    fn files_go_out_of_the_top_of_a_drive_and_come_to_it() {
        let overlay = Overlay::default();
        let [old, new] = [r"C:\old", r"C:\new"].map(PathBuf::from);
        overlay.set(1, vec![old], vec![coming(new)]);
        let listed = Listed {
            name: "old".into(),
            ..coming(PathBuf::new()).listed
        };
        let mut files = vec![named(listed, &ShownNames::new())];
        let missing = overlay.now().mark_folder(Path::new(r"C:\"), &mut files);
        assert!(files[0].is_going);
        assert_eq!(missing[0].name, "new");
    }

    #[tokio::test]
    async fn what_was_cut_is_pending_until_the_clipboard_has_something_else() {
        let (lists, folder) = (Lists::default(), sandbox("lists-cut-files"));
        fs::write(folder.join("a"), "").unwrap();
        let (list, _) = open(&lists, &folder).await.unwrap();
        let number = klarsyn_winfs::clipboard::number();
        lists.overlay.cut(vec![folder.join("a")], number);
        check(&lists, list, &[]).unwrap().unwrap();
        assert_eq!(rows(&lists, list), [pending(1, "a")]);
        assert!(lists.overlay.is_pending(&folder.join("a")));

        lists.overlay.clipboard_changes();
        check(&lists, list, &[]).unwrap().unwrap();
        assert_eq!(rows(&lists, list), [there(1, "a")]);
    }

    /// A job can end while the folder is being read.
    #[tokio::test]
    async fn rows_never_flicker_while_files_are_moved() {
        let (lists, folder) = (Lists::default(), sandbox("lists-flicker"));
        let name = |round: u32| folder.join(format!("file {round}"));
        fs::write(name(0), "").unwrap();
        let (list, _) = open(&lists, &folder).await.unwrap();
        let looked = AtomicU32::new(0);
        std::thread::scope(|scope| {
            let job = scope.spawn(|| {
                for round in 0..500 {
                    let (from, to) = (name(round), name(round + 1));
                    let (going, new) = (vec![from.clone()], vec![coming(to.clone())]);
                    lists.overlay.set(1, going, new);
                    fs::rename(&from, to).unwrap();
                    lists.overlay.end(1, vec![from]);
                    // Nobody moves a file twice while its folder is read once
                    let (before, start) = (looked.load(Relaxed), Instant::now());
                    while looked.load(Relaxed) == before && start.elapsed().as_secs() < 1 {
                        std::thread::yield_now();
                    }
                }
            });
            let mut last = 0;
            while !job.is_finished() {
                let _ = check(&lists, list, &[]).unwrap();
                let rows = rows(&lists, list);
                let [(_, name, _)] = &rows[..] else {
                    panic!("not one row: {rows:?}");
                };
                let round = name[5..].parse().unwrap();
                assert!(round >= last, "{round} came after {last}");
                last = round;
                looked.fetch_add(1, Relaxed);
            }
        });
    }

    /// A folder that takes longer than anybody wants to wait.
    #[test]
    fn the_first_files_are_there_before_the_rest() {
        let folder = sandbox("lists-slow");
        for number in 0..300 {
            fs::write(folder.join(format!("{number}")), "").unwrap();
        }
        let source = Source::Folder(folder.clone());
        let slow = Arc::new(Open::new(source, Arrangement::default(), Arc::default()));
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

        // Files that are going away aren't there for a moment either
        let overlay = Arc::<Overlay>::default();
        overlay.set(1, vec![folder.clone()], vec![]);
        let source = Source::Folder(folder.clone());
        let going = Arc::new(Open::new(source, Arrangement::default(), overlay));
        let _window = going.clone();
        going.read_folder(&folder, &shown);
        let none = going.check(&[], &nobody(), None).unwrap().unwrap();
        assert_eq!((none.rows, none.newest, none.gone), (0, 0, vec![]));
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
    fn deleted_results_are_gone_before_the_service_knows() {
        let folder = sandbox("lists-deleted");
        fs::create_dir(folder.join("inner")).unwrap();
        let names = ["a.txt", r"inner\b.txt", "c.txt", "d.txt"].map(|name| folder.join(name));
        let known = names.iter().map(|path| {
            fs::write(path, "").unwrap();
            row(&path.display().to_string(), 1)
        });
        let known = known.chain([row(r"C:\Windows\e.txt", 1), row(r"C:\Windows\f.txt", 1)]);
        let service = StandIn::start("lists-deleted", known.collect());
        let mut window = Window::new(&service);
        let list = window.search(".txt", BEST_FIRST, None).list;
        window.check(list, &[]);
        let overlay = window.lists.overlay.clone();

        let going = vec![folder.join("inner"), r"C:\Windows\e.txt".into()];
        // Another file takes the place of the last one
        let new = vec![coming(names[3].clone())];
        overlay.set(1, [&going[..], &names[3..]].concat(), new);
        let news = window.check(list, &[6]).unwrap();
        assert!(!window.lists.get(list).unwrap().may_be_different());
        let found = news.found.unwrap();
        assert_eq!((news.rows, news.places), (4, vec![Some(3)]));
        assert_eq!((found.total, found.in_system_folders), (4, 1));
        let without = ["a.txt", "c.txt", "d.txt", "f.txt"];
        assert_eq!(window.names(list, 0, 9), without);
        let is_pending = |row: Entry| row.is_pending;
        let rows = window.lists.get(list).unwrap().rows(0, 9);
        let rows: Vec<bool> = rows.into_iter().map(is_pending).collect();
        assert_eq!(rows, [false, false, true, false]);
        // Also in a new search
        let opened = window.search(".txt", BEST_FIRST, None);
        assert_eq!((opened.rows.len(), opened.overview.rows), (4, 4));

        // The job didn't work out, and they are back where they were
        overlay.end(1, vec![]);
        assert_eq!(window.check(list, &[]).unwrap().rows, 5); // there never was an `e.txt`
        let all = ["a.txt", "b.txt", "c.txt", "d.txt", "f.txt"];
        assert_eq!(window.names(list, 0, 9), all);

        overlay.set(2, going.clone(), vec![]);
        fs::remove_dir_all(&going[0]).unwrap();
        overlay.end(2, going.clone());
        window.check_later(list, &[]);
        assert_eq!(window.names(list, 0, 9), without);
        // Somebody takes it out of the Recycle Bin
        fs::create_dir(&going[0]).unwrap();
        fs::write(&names[1], "").unwrap();
        assert_eq!(window.check_later(list, &[]).unwrap().rows, 5);
        assert_eq!(window.names(list, 0, 9), all);

        // The service has had its time, so what it says counts again
        overlay.wait(Duration::from_secs(4));
        window.check_later(list, &[]);
        assert_eq!(window.names(list, 0, 9), all);
        overlay.wait(Duration::from_secs(1));
        window.check_later(list, &[]);
        assert_eq!(window.names(list, 4, 9), ["e.txt", "f.txt"]);
    }

    #[test]
    fn deleted_results_stay_away_without_the_service() {
        let folder = sandbox("lists-deleted-walk");
        let paths = ["a.txt", "b.txt"].map(|name| folder.join(name));
        let known = paths.each_ref().map(|path| {
            fs::write(path, "").unwrap();
            row(&path.display().to_string(), 1)
        });
        let service = StandIn::start("lists-deleted-walk", known.to_vec());
        let mut window = Window::new(&service);
        window.folder = folder;
        let before = window.search(".txt", BEST_FIRST, None).list;
        drop(service);
        // The app remembers for a minute what it has seen in the folder
        assert_eq!(window.walk(".txt"), ["a.txt", "b.txt"]);
        let after = window.search(".txt", BEST_FIRST, None).list;

        let overlay = window.lists.overlay.clone();
        let going = vec![paths[0].clone()];
        overlay.set(1, going.clone(), vec![]);
        for list in [before, after] {
            assert_eq!(window.check_later(list, &[]).unwrap().gone, [1]);
        }
        fs::remove_file(&paths[0]).unwrap();
        overlay.end(1, going);
        overlay.wait(Duration::from_secs(50));
        for list in [before, after] {
            window.check_later(list, &[]);
            assert_eq!(window.names(list, 0, 9), ["b.txt"]);
        }
        let list = window.search(".txt", BEST_FIRST, None).list;
        assert_eq!(window.names(list, 0, 9), ["b.txt"]);
    }

    /// Deleting asks first when a result is in such a folder. Somebody can type the whole name too.
    #[test]
    fn a_result_in_a_system_folder_is_known_by_every_query() {
        let folder = sandbox("lists-system-exact");
        // The sandbox itself is in `AppData`
        for name in ["one", "two"] {
            fs::create_dir(folder.join(name)).unwrap();
            fs::write(folder.join(name).join("config.json"), "").unwrap();
        }
        let service = StandIn::start("lists-system-exact", vec![]);
        let mut window = Window::new(&service);
        window.folder = folder;
        drop(service);
        for query in ["onfig.json", "config.json", "config"] {
            assert_eq!(window.walk(query).len(), 2);
            let list = window.search(query, BEST_FIRST, None).list;
            let all = Some(AllBut {
                until: 99,
                except: vec![],
            });
            let ids = vec![];
            let chosen = window.lists.chosen(&Rows { list, ids, all });
            let system = chosen.iter().filter(|file| file.in_system_folder);
            assert_eq!((chosen.len(), system.count()), (2, 2), "{query}");
        }
    }

    /// The sandbox is in `AppData`, and whoever has opened such a folder knows where they are.
    #[tokio::test]
    async fn a_file_in_an_open_folder_is_never_called_a_system_file() {
        let (lists, folder) = (Lists::default(), sandbox("lists-system-open"));
        fs::write(folder.join("a"), "").unwrap();
        let (list, _) = open(&lists, &folder).await.unwrap();
        let (ids, all) = (vec![1], None);
        let chosen = Chosen {
            path: folder.join("a"),
            in_system_folder: false,
        };
        assert_eq!(lists.chosen(&Rows { list, ids, all }), [chosen]);
    }

    #[test]
    fn selected_results_have_their_whole_path() {
        let names = [r"C:\Windows\a.txt", r"C:\Users\b.txt", r"C:\Users\c.txt"];
        let service = StandIn::start("lists-chosen", names.map(|name| row(name, 1)).to_vec());
        let mut window = Window::new(&service);
        let list = window.search(".txt", BEST_FIRST, None).list;
        let all = Some(AllBut {
            until: 3,
            except: vec![2],
        });
        let rows = Rows {
            list,
            ids: vec![],
            all,
        };
        let expected = [(names[1], false), (names[0], true)];
        let chosen = expected.map(|(path, in_system_folder)| Chosen {
            path: path.into(),
            in_system_folder,
        });
        assert_eq!(window.lists.chosen(&rows), chosen);
        let open = window.lists.get(list).unwrap();
        let first = open.chosen_rows(&rows, 1).remove(0);
        assert_eq!(
            (&*first.item.path, first.item.marks),
            (names[1], vec![(1, 5)])
        );
        // A new file is not selected, and one that goes away isn't any more
        service.change(|rows| rows.insert(0, row(r"C:\Users\new.txt", 1)));
        window.lists.overlay.set(1, vec![names[0].into()], vec![]);
        window.check_later(list, &[]);
        assert_eq!(window.lists.chosen(&rows), chosen[..1]);
        window.lists.overlay.set(1, vec![], vec![]);
        let closed = Rows { list: 99, ..rows };
        assert_eq!(window.lists.chosen(&closed), []);
    }

    #[test]
    fn results_with_the_same_name_are_all_found() {
        let names = [r"C:\Windows\a.txt", r"C:\Users\b.txt", r"C:\Users\a.txt"];
        let service = StandIn::start("lists-find", names.map(|name| row(name, 1)).to_vec());
        let mut window = Window::new(&service);
        let list = window.search(".txt", BEST_FIRST, None).list;
        let open = window.lists.get(list).unwrap();
        let find = |name: &str| lock(&open.now).list.find(&[name.to_owned()]);
        assert_eq!(find("a.txt"), [(2, 1), (3, 2)]);
        assert_eq!([find(names[2]), find("txt"), find("A.txt")], [[]; 3]);

        let paths = |ids: &[u32], most| {
            let ids = ids.to_vec();
            let rows = open.chosen_rows(
                &Rows {
                    list,
                    ids,
                    all: None,
                },
                most,
            );
            let paths = rows.into_iter().map(|row| row.item.path);
            paths.collect::<Vec<_>>()
        };
        // From top to bottom, whatever was selected first
        assert_eq!(paths(&[3, 2], 9), [names[2], names[0]]);
        assert_eq!(paths(&[3, 2, 1], 2), [names[1], names[2]]);
        assert_eq!(paths(&[3, 2], 0), [""; 0]);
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
