//! Everything the window can ask for. None of these run on the main thread.

use std::{
    io,
    path::{Path, PathBuf},
};

use klarsyn_protocol::Status;
use klarsyn_winfs::OpenError;
use serde::Serialize;
use tauri::{AppHandle, Manager, State, async_runtime::spawn_blocking};

use crate::{
    client::Problem,
    search::Finder,
    settings::{self, Loaded, Settings},
};

/// A row the way the window draws it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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
pub async fn status(finder: State<'_, Finder>) -> Result<Status, Problem> {
    finder.status().await
}

/// Opens a file. For a shortcut to a folder, that folder comes back for the window to show.
#[tauri::command]
pub async fn open(path: PathBuf) -> Result<Option<PathBuf>, NotOpened> {
    let done = spawn_blocking(move || klarsyn_winfs::open(&path)).await;
    Ok(done.map_err(|error| NotOpened::Refused(error.to_string()))??)
}

/// Does something with a file or a folder on a worker thread.
async fn with(path: PathBuf, work: fn(&Path) -> Result<(), OpenError>) -> Result<(), NotOpened> {
    let done = spawn_blocking(move || work(&path)).await;
    Ok(done.map_err(|error| NotOpened::Refused(error.to_string()))??)
}

/// Lets somebody choose the program.
#[tauri::command]
pub async fn open_with(path: PathBuf) -> Result<(), NotOpened> {
    with(path, klarsyn_winfs::open_with).await
}

#[tauri::command]
pub async fn show_properties(path: PathBuf) -> Result<(), NotOpened> {
    with(path, klarsyn_winfs::show_properties).await
}

#[tauri::command]
pub async fn open_terminal(folder: PathBuf) -> Result<(), NotOpened> {
    with(folder, klarsyn_winfs::open_terminal).await
}

#[tauri::command]
pub async fn open_code(folder: PathBuf) -> Result<(), NotOpened> {
    with(folder, klarsyn_winfs::open_code).await
}

/// Whether VS Code is installed.
#[tauri::command]
pub async fn has_code() -> bool {
    let has_code = spawn_blocking(klarsyn_winfs::has_code).await;
    has_code.unwrap_or_default()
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
