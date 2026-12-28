//! Everything the window can ask for. None of these run on the main thread.

use std::{
    io,
    path::{Path, PathBuf},
};

use klarsyn_core::Query;
use klarsyn_protocol::{
    Answer, LONGEST_QUERY, Question, Results, Row, State as IndexState, Status,
};
use klarsyn_winfs::OpenError;
use serde::Serialize;
use tauri::{AppHandle, Manager, State, async_runtime::spawn_blocking};
use tokio::sync::OnceCell;

use crate::{
    client::{Client, Problem},
    folders::{Fitting, Folders},
    settings::{self, Loaded, Settings},
    walk::{Walked, Walks},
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
    /// How much of the folder was seen, when the app went through it without the service.
    pub walked: Option<Walked>,
    /// Why the service didn't answer.
    pub problem: Option<Problem>,
}

/// Why a file or folder wasn't opened.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum NotOpened {
    Gone,
    /// This user may not look into the folder.
    Closed,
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

impl From<io::Error> for NotOpened {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Self::Gone,
            io::ErrorKind::PermissionDenied => Self::Closed,
            _ => Self::Refused(error.to_string()),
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

/// Finds names, everywhere or only in this folder and under it. `id` goes up with every search, and
/// nothing comes back when a newer one was sent. Without the service only the folder is searched.
#[tauri::command]
pub async fn search(
    id: u64,
    query: String,
    folder: PathBuf,
    everywhere: bool,
    app: AppHandle,
    client: State<'_, Client>,
    folders: State<'_, OnceCell<Folders>>,
) -> Result<Option<Found>, ()> {
    let nothing_typed = Query::parse(&query).is_empty();
    let inside = spawn_blocking(move || real_folder(&folder)).await;
    let inside = inside.map_err(|_| ())?;
    let in_folder = format!("in:\"{}\" {query}", inside.display());
    let answer = if everywhere || nothing_typed {
        ask(&client, id, &query, None).await
    } else {
        ask(&client, id, &in_folder, Some(&inside)).await
    };
    let (results, walked, problem) = match answer {
        Ok(Some(results)) => {
            app.state::<Walks>().forget();
            (results, None, None)
        }
        Ok(None) => return Ok(None),
        Err(problem) => {
            let asked = Query::parse(&in_folder);
            let app = app.clone();
            let walk = move || {
                let walks = app.state::<Walks>();
                walks.search(id, &inside, &asked, FIRST_ROWS)
            };
            let (results, walked) = spawn_blocking(walk).await.map_err(|_| ())?;
            (results, Some(walked), problem)
        }
    };
    // The app adds only what is in the same place as the rest
    let parsed = match everywhere && walked.is_none() {
        true => Query::parse(&query),
        false => Query::parse(&in_folder),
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
        walked,
        problem,
    }))
}

/// Asks the service. Fails when it can't know the answer, with the problem if there is one.
async fn ask(
    client: &Client,
    id: u64,
    query: &str,
    folder: Option<&Path>,
) -> Result<Option<Results>, Option<Problem>> {
    if query.chars().count() > LONGEST_QUERY {
        return Err(None);
    }
    let search = |query: String, limit| Question::Search { query, limit };
    let answer = client.ask(id, search(query.to_owned(), FIRST_ROWS));
    let Answer::Results(results) = answer.await.map_err(Some)? else {
        return Ok(None);
    };
    // Before anybody hears that a folder doesn't have it, the service must know that drive at all
    let drive = folder.and_then(|folder| folder.components().next());
    if let Some(drive) = drive.filter(|_| results.total == 0) {
        let everything = format!("in:\"{}\\\"", drive.as_os_str().display());
        let answer = client.ask(id, search(everything, 0)).await.map_err(Some)?;
        let is_empty = |known: &Results| known.total == 0 && known.state == IndexState::UpToDate;
        if matches!(&answer, Answer::Results(known) if is_empty(known)) {
            return Err(None);
        }
    }
    Ok(Some(results))
}

/// Where the files in this folder really are. The service has them there, and not behind a link.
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
    walks: State<'_, Walks>,
) -> Result<Option<Vec<Option<Item>>>, Problem> {
    let question = Question::Rows {
        search,
        start,
        count,
    };
    let rows = match walks.rows(search, start, count) {
        Some(rows) => rows,
        None => match client.ask(0, question).await? {
            Answer::Rows { rows } => rows,
            _ => return Ok(None),
        },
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

/// Opens a file. For a shortcut to a folder, that folder comes back for the window to show.
#[tauri::command]
pub async fn open(path: PathBuf) -> Result<Option<PathBuf>, NotOpened> {
    let done = spawn_blocking(move || klarsyn_winfs::open(&path)).await;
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
    // The installed app is in daily use, and trying things out may not change its settings
    if !cfg!(feature = "real-files") {
        return Ok(std::env::temp_dir().join(r"klarsyn-sandbox\Klarsyn"));
    }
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
