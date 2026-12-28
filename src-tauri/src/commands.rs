//! Everything the window can ask for. None of these run on the main thread.

use std::path::{Path, PathBuf};

use klarsyn_core::Query;
use klarsyn_protocol::{Answer, Question, Row, State as IndexState, Status};
use klarsyn_winfs::OpenError;
use serde::Serialize;
use tauri::{AppHandle, Manager, State, async_runtime::spawn_blocking};
use tokio::sync::OnceCell;

use crate::{
    client::{Client, Problem},
    folders::{Fitting, Folders},
    settings::{self, Loaded, Settings},
};

/// How many rows come with a search. The others follow while somebody scrolls.
const FIRST_ROWS: usize = 200;

/// A row the way the window draws it.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Item {
    pub path: String,
    /// The name on the screen. For some of Windows' own folders that isn't the end of the path.
    pub name: String,
    /// The typed parts of the name, each from one position in the JavaScript string to another.
    pub marks: Vec<(usize, usize)>,
    pub is_folder: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: u32,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Found {
    /// Everything that was found, also when there are fewer rows.
    pub total: usize,
    /// How many of those come last, under their own heading, because they are in a system folder.
    pub in_system_folders: usize,
    /// How many of the first rows the app has found itself. The service doesn't count those.
    pub added: usize,
    /// How complete the index was when this was found.
    #[cfg_attr(test, ts(type = "import(\"./State\").State"))]
    pub state: IndexState,
    /// The first rows. A file that is gone by now has none.
    pub rows: Vec<Option<Item>>,
    /// The very last rows, which the app has found itself as well.
    pub last: Vec<Item>,
}

/// Why a file wasn't opened.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum NotOpened {
    Gone,
    TooLong,
    /// What Windows says about it, in the language of Windows.
    Refused(String),
}

impl From<OpenError> for NotOpened {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::Gone => Self::Gone,
            OpenError::TooLong => Self::TooLong,
            OpenError::Windows(error) => Self::Refused(error.to_string()),
        }
    }
}

#[tauri::command]
pub async fn status(client: State<'_, Client>) -> Result<Status, Problem> {
    match client.ask(0, Question::Status).await? {
        Answer::Status(status) => Ok(status),
        _ => Err(Problem::NotRunning),
    }
}

/// Finds names. `id` goes up with every search, and nothing comes back when a newer one was sent.
#[tauri::command]
pub async fn search(
    id: u64,
    query: String,
    client: State<'_, Client>,
    folders: State<'_, OnceCell<Folders>>,
) -> Result<Option<Found>, Problem> {
    let parsed = Query::parse(&query);
    let limit = FIRST_ROWS;
    let answer = client.ask(id, Question::Search { query, limit }).await?;
    let Answer::Results(results) = answer else {
        return Ok(None);
    };
    let folders = folders.get();
    let Fitting { first, last } = folders.map_or_else(Fitting::default, |all| all.find(&parsed));
    let added = first.len();
    let rows = first.into_iter().map(Some).chain(results.rows);
    let to_item = |row| item(row, &parsed, folders);
    Ok(Some(Found {
        total: results.total + added + last.len(),
        in_system_folders: results.in_system_folders + last.len(),
        added,
        state: results.state,
        rows: rows.map(|row| row.map(to_item)).collect(),
        last: last.into_iter().map(to_item).collect(),
    }))
}

/// More rows of the search with this number. `start` doesn't count the rows that the app has added.
/// Nothing comes back when the service no longer has that list.
#[tauri::command]
pub async fn rows(
    search: u64,
    query: String,
    start: usize,
    count: usize,
    client: State<'_, Client>,
    folders: State<'_, OnceCell<Folders>>,
) -> Result<Option<Vec<Option<Item>>>, Problem> {
    let question = Question::Rows {
        search,
        start,
        count,
    };
    let Answer::Rows { rows } = client.ask(0, question).await? else {
        return Ok(None);
    };
    let (query, folders) = (Query::parse(&query), folders.get());
    let to_item = |row| item(row, &query, folders);
    Ok(Some(rows.into_iter().map(|row| row.map(to_item)).collect()))
}

fn item(row: Row, query: &Query, folders: Option<&Folders>) -> Item {
    let shown = folders.and_then(|folders| folders.shown_name(&row.path));
    let real = row.path.rsplit('\\').next().unwrap_or_default();
    let name = shown.unwrap_or(real).to_owned();
    // JavaScript counts in UTF-16
    let position = |at: usize| name[..at].encode_utf16().count();
    let marks = query.marks(&name).into_iter();
    let marks = marks.map(|mark| (position(mark.start), position(mark.end)));
    Item {
        marks: marks.collect(),
        name,
        path: row.path,
        is_folder: row.is_folder,
        size: row.size,
        modified: row.modified,
    }
}

/// Windows can take a moment for this, so it is done once, when the app starts.
pub async fn load_folders(app: AppHandle) {
    let folders = spawn_blocking(|| klarsyn_winfs::shown_folders().map(Folders::new));
    // Without them every file is still found by its real name
    if let Ok(Ok(folders)) = folders.await {
        let _ = app.state::<OnceCell<Folders>>().set(folders);
    }
}

#[tauri::command]
pub async fn open(path: PathBuf) -> Result<(), NotOpened> {
    in_the_background(move || klarsyn_winfs::open(&path)).await
}

#[tauri::command]
pub async fn show_in_folder(path: PathBuf) -> Result<(), NotOpened> {
    in_the_background(move || klarsyn_winfs::show_in_folder(&path)).await
}

async fn in_the_background(
    work: impl FnOnce() -> Result<(), OpenError> + Send + 'static,
) -> Result<(), NotOpened> {
    let done = spawn_blocking(work).await;
    Ok(done.map_err(|error| NotOpened::Refused(error.to_string()))??)
}

/// Windows asks for admin rights first.
#[tauri::command]
pub async fn start_service() -> Result<(), String> {
    let work = || {
        let app = std::env::current_exe()?;
        let folder = app.parent().unwrap_or(Path::new(""));
        klarsyn_winfs::start_service(&folder.join("klarsyn-service.exe"))
    };
    let done = spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?;
    done.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn load_settings(app: AppHandle) -> Result<Loaded, String> {
    let folder = settings_folder(&app)?;
    let loaded = spawn_blocking(move || settings::load(&folder)).await;
    loaded.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let folder = settings_folder(&app)?;
    let saved = spawn_blocking(move || settings::save(&folder, &settings)).await;
    saved
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

fn settings_folder(app: &AppHandle) -> Result<PathBuf, String> {
    let folder = app.path().data_dir().map_err(|error| error.to_string())?;
    Ok(folder.join("Klarsyn"))
}

#[cfg(test)]
mod tests {
    use klarsyn_winfs::ShownFolder;

    use super::*;

    #[test]
    fn a_row_has_the_name_on_the_screen_and_marks_that_javascript_understands() {
        let folders = Folders::new(vec![ShownFolder {
            path: r"C:\Users\Public\Documents".into(),
            name: "Public Documents".into(),
        }]);
        let item = |path: &str, typed: &str| {
            let row = Row {
                path: path.into(),
                is_folder: false,
                size: 7,
                modified: 9,
            };
            let Item { name, marks, .. } = item(row, &Query::parse(typed), Some(&folders));
            (name, marks)
        };
        let documents = item(r"C:\Users\Public\Documents", "documents");
        assert_eq!(documents, ("Public Documents".into(), vec![(7, 16)]));
        // The emoji is four bytes in Rust and two units in JavaScript
        let emoji = item(r"C:\😀 Køkken.txt", "kok .txt");
        assert_eq!(emoji, ("😀 Køkken.txt".into(), vec![(3, 6), (9, 13)]));
    }
}
