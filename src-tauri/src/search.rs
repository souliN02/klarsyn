//! Finding names, for a list that stays up to date. The search service knows them all. When it can't
//! answer, the app goes through the open folder itself.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

use klarsyn_core::Query;
use klarsyn_protocol::{Answer, LONGEST_QUERY, MOST_ROWS, Question, Results, Row, State, Status};
use klarsyn_winfs::Listed;
use serde::Serialize;
use tauri::async_runtime::block_on;

use crate::{
    client::{Client, Problem},
    folders::{Fitting, Folders},
    list::{Entry, Named, windows_date},
    walk::{Walk, Walked, Walks},
};

/// How many rows come at once. The others follow when the typing stops.
pub const FIRST_ROWS: usize = 200;
/// With more results than this, only the best ones get a row, and the list can't be sorted.
const MOST: usize = 100_000;
const BEST: usize = 10_000;

const FOLDER: u32 = 0x10; // FILE_ATTRIBUTE_DIRECTORY

/// Everybody who can find names.
pub struct Finder {
    /// For whoever is typing. The service drops a search when a newer one comes.
    typing: Client,
    /// For the lists that are on the screen, so they never stop somebody who is typing. The service
    /// only remembers the last search of a connection, so this is for one list at a time.
    lists: tokio::sync::Mutex<Client>,
    /// The number of the newest search that was typed.
    newest: AtomicU64,
    /// How many searches were made for lists.
    count: AtomicU64,
    walks: Walks,
}

impl Finder {
    pub fn new(pipe: &str, check: bool) -> Self {
        Self {
            typing: Client::new(pipe, check),
            lists: tokio::sync::Mutex::new(Client::new(pipe, check)),
            newest: AtomicU64::default(),
            count: AtomicU64::default(),
            walks: Walks::default(),
        }
    }

    pub async fn status(&self) -> Result<Status, Problem> {
        match self.typing.ask(0, Question::Status).await? {
            Answer::Status(status) => Ok(status),
            _ => Err(Problem::NotRunning),
        }
    }

    /// Nobody has typed anything since the search with this number.
    pub fn is_newest(&self, id: u64) -> bool {
        self.newest.load(Relaxed) == id
    }
}

/// What the window has to know about results besides their rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Found {
    /// Everything that was found, also when there are fewer rows.
    pub total: usize,
    /// How many of those come last, under their own heading, because they are in a system folder.
    pub in_system_folders: usize,
    /// There are too many to sort, and only the best ones have a row.
    pub is_cut: bool,
    /// How complete the index was when this was found.
    #[cfg_attr(test, ts(type = "import(\"./State\").State"))]
    pub state: State,
    /// How much of the folder was seen, when the app went through it without the service.
    pub walked: Option<Walked>,
}

impl Found {
    /// How many rows there are when all of them have come.
    pub fn rows(&self) -> usize {
        if self.is_cut { BEST } else { self.total }
    }
}

fn rows_of(total: usize) -> usize {
    if total > MOST { BEST } else { total }
}

/// What a search gives to its list.
pub struct Outcome {
    pub found: Found,
    pub files: Vec<Named>,
    /// There are more rows to come.
    pub is_first: bool,
}

/// A search that somebody has typed.
pub struct Search {
    typed: String,
    /// The same, but only for what is in the folder and under it.
    in_folder: String,
    everywhere: bool,
    /// Where the files of the folder really are. The service has them there, and not behind a link.
    folder: PathBuf,
    /// Kept as long as the list is open, or another pane could make this one begin again and again.
    walk: Mutex<Option<Arc<Walk>>>,
}

/// What the service says to a search.
enum Reply {
    Found(Results),
    /// Something newer was typed, or the service has lost its list.
    Dropped,
    /// It isn't running, or it can't know the answer.
    Unknown,
}

impl Search {
    pub fn new(typed: String, folder: &Path, everywhere: bool) -> Self {
        let folder = real_folder(folder);
        Self {
            in_folder: format!("in:\"{}\" {typed}", folder.display()),
            // There is nothing to look for in the folder either, such as with a lone `ext:`
            everywhere: everywhere || Query::parse(&typed).is_empty(),
            typed,
            folder,
            walk: Mutex::default(),
        }
    }

    /// The best rows at once, for whoever is typing. Nothing when something newer was typed.
    pub fn first(&self, finder: &Finder, folders: Option<&Folders>, id: u64) -> Option<Outcome> {
        finder.newest.fetch_max(id, Relaxed);
        match block_on(self.ask(&finder.typing, id, FIRST_ROWS)) {
            Reply::Found(results) => Some(self.answered(finder, results, folders)),
            Reply::Dropped => None,
            Reply::Unknown => Some(self.walk(finder, folders, FIRST_ROWS)),
        }
    }

    /// Every row that the list gets, as things are now. Nothing when the list stays as it was: when
    /// this didn't work out, when `is_wanted` says that nobody waits for it any more, or when it
    /// `is_good` and there is no service to ask.
    pub fn all(
        &self,
        finder: &Finder,
        folders: Option<&Folders>,
        is_good: bool,
        is_wanted: impl Fn() -> bool,
    ) -> Option<Outcome> {
        match block_on(self.ask_for_all(finder, is_wanted)) {
            Reply::Found(results) => Some(self.answered(finder, results, folders)),
            Reply::Unknown if !is_good => Some(self.walk(finder, folders, MOST)),
            Reply::Dropped | Reply::Unknown => None,
        }
    }

    async fn ask_for_all(&self, finder: &Finder, is_wanted: impl Fn() -> bool) -> Reply {
        let client = finder.lists.lock().await;
        let id = finder.count.fetch_add(1, Relaxed) + 1;
        let mut reply = self.ask(&client, id, MOST_ROWS).await;
        if let Reply::Found(results) = &mut reply {
            while results.rows.len() < rows_of(results.total) {
                let question = Question::Rows {
                    search: id,
                    start: results.rows.len(),
                    count: MOST_ROWS,
                };
                match client.ask(0, question).await {
                    Ok(Answer::Rows { rows }) if !rows.is_empty() && is_wanted() => {
                        results.rows.extend(rows);
                    }
                    _ => return Reply::Dropped,
                }
            }
        }
        // Until the next question the service keeps all that it has found. For one letter that is
        // 26 MB, and nobody needs it any more
        let query = String::new();
        let _ = client.ask(id, Question::Search { query, limit: 0 }).await;
        reply
    }

    async fn ask(&self, client: &Client, id: u64, limit: usize) -> Reply {
        let query = if self.everywhere {
            &self.typed
        } else {
            &self.in_folder
        };
        if query.chars().count() > LONGEST_QUERY {
            return Reply::Unknown;
        }
        let search = |query: String, limit| client.ask(id, Question::Search { query, limit });
        let results = match search(query.clone(), limit).await {
            Ok(Answer::Results(results)) => results,
            Ok(_) => return Reply::Dropped,
            Err(_) => return Reply::Unknown,
        };
        // Before anybody hears that a folder doesn't have it, the service must know that drive at all
        let drive = self.folder.components().next();
        if let Some(drive) = drive.filter(|_| !self.everywhere && results.total == 0) {
            let everything = format!("in:\"{}\\\"", drive.as_os_str().display());
            match search(everything, 0).await {
                Ok(Answer::Results(known)) if known.total > 0 || known.state != State::UpToDate => {
                }
                Ok(Answer::Results(_)) | Err(_) => return Reply::Unknown,
                Ok(_) => return Reply::Dropped,
            }
        }
        Reply::Found(results)
    }

    fn answered(&self, finder: &Finder, results: Results, folders: Option<&Folders>) -> Outcome {
        finder.walks.forget();
        *self.last_walk() = None;
        self.outcome(results, None, folders)
    }

    /// Goes through the folder, and finds what was seen of it so far.
    fn walk(&self, finder: &Finder, folders: Option<&Folders>, limit: usize) -> Outcome {
        let mut last = self.last_walk();
        let walk = last.take().filter(|walk| walk.is_good());
        let walk = walk.unwrap_or_else(|| finder.walks.through(&self.folder));
        let (mut results, walked) = walk.search(&Query::parse(&self.in_folder), limit);
        *last = Some(walk);
        drop(last);
        results.rows.truncate(rows_of(results.total));
        self.outcome(results, Some(walked), folders)
    }

    fn last_walk(&self) -> MutexGuard<'_, Option<Arc<Walk>>> {
        self.walk.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds the folders that only fit by what Windows calls them. The service doesn't know those
    /// names.
    fn outcome(
        &self,
        results: Results,
        walked: Option<Walked>,
        folders: Option<&Folders>,
    ) -> Outcome {
        // Only what is in the same place as the rest
        let query = match self.everywhere && walked.is_none() {
            true => Query::parse(&self.typed),
            false => Query::parse(&self.in_folder),
        };
        let added = folders.map_or_else(Fitting::default, |folders| folders.find(&query));
        let (total, here) = (results.total, results.rows.len());
        let ordinary = total - results.in_system_folders;
        let mut found = Found {
            total: total + added.first.len() + added.last.len(),
            in_system_folders: results.in_system_folders + added.last.len(),
            is_cut: total > MOST,
            state: results.state,
            walked,
        };

        // A file that is gone by now has no row
        let rows = results.rows.into_iter().enumerate();
        let rows = rows.filter_map(|(place, row)| Some((row?, place >= ordinary)));
        let first = added.first.into_iter().map(|row| (row, false));
        // These come below all others, so not before the others are here
        let last = added.last.into_iter().filter(|_| here == total);
        let files = first.chain(rows).chain(last.map(|row| (row, true)));
        let files = files.map(|(row, in_system_folder)| named(row, in_system_folder, folders));
        let files: Vec<Named> = files.collect();
        if here == total {
            found.total = files.len();
            found.in_system_folders = files.iter().filter(|file| file.in_system_folder).count();
        }
        Outcome {
            found,
            files,
            is_first: here < rows_of(total),
        }
    }

    /// Shows why each of these was found.
    pub fn mark(&self, rows: &mut [Entry]) {
        let query = Query::parse(&self.typed);
        for Entry { item, .. } in rows {
            item.marks = marks(&query, &item.name);
        }
    }
}

/// The typed parts of a name, by their positions in a JavaScript string.
fn marks(query: &Query, name: &str) -> Vec<(usize, usize)> {
    let position = |at: usize| name[..at].encode_utf16().count();
    let marks = query.marks(name).into_iter();
    marks
        .map(|mark| (position(mark.start), position(mark.end)))
        .collect()
}

fn named(row: Row, in_system_folder: bool, folders: Option<&Folders>) -> Named {
    let shown = folders.filter(|_| row.is_folder);
    let shown = shown.and_then(|folders| folders.shown_name(&row.path));
    let real = row.path.rsplit('\\').next().unwrap_or_default();
    Named {
        shown: Some(shown.unwrap_or(real).to_owned()),
        listed: Listed {
            attributes: if row.is_folder { FOLDER } else { 0 },
            is_link: false,
            size: row.size,
            modified: windows_date(row.modified),
            name: row.path,
        },
        in_system_folder,
        is_going: false,
        is_pending: false,
    }
}

fn real_folder(folder: &Path) -> PathBuf {
    let Ok(real) = folder.canonicalize() else {
        return folder.to_owned();
    };
    let real = real.display().to_string();
    match real.strip_prefix(r"\\?\UNC\") {
        Some(network) => PathBuf::from(format!(r"\\{network}")),
        None => PathBuf::from(real.trim_start_matches(r"\\?\")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_where_javascript_looks_for_them() {
        let marked = |name: &str, typed: &str| marks(&Query::parse(typed), name);
        assert_eq!(marked("Public Documents", "documents"), [(7, 16)]);
        // The emoji is four bytes in Rust and two units in JavaScript
        assert_eq!(marked("😀 Køkken.txt", "kok .txt"), [(3, 6), (9, 13)]);
    }
}
