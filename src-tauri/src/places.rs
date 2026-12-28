//! The places in the sidebar and above the list, and where a typed address leads.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use klarsyn_winfs::{Drive, as_written, open_in_explorer};
use serde::Serialize;
use tauri::{State, async_runtime::spawn_blocking};
use tokio::sync::OnceCell;

use crate::{commands::NotOpened, folders::Folders};

/// A folder or a drive, with what it is called on the screen.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Place {
    pub path: String,
    pub name: String,
}

impl Place {
    fn new(folder: &Path, folders: &Folders) -> Self {
        let path = folder.display().to_string();
        let name = match (folders.shown_name(&path), folder.file_name()) {
            (Some(shown), _) => shown.to_owned(),
            (None, Some(name)) => name.to_string_lossy().into_owned(),
            (None, None) => path.trim_end_matches('\\').to_owned(), // a drive
        };
        Self { path, name }
    }
}

/// What these folders are called on the screen.
#[tauri::command]
pub async fn name_folders(
    paths: Vec<PathBuf>,
    folders: State<'_, OnceCell<Folders>>,
) -> Result<Vec<Place>, ()> {
    let folders = Folders::load(&folders).await;
    let places = paths.iter().map(|path| Place::new(path, folders));
    Ok(places.collect())
}

#[tauri::command]
pub async fn drives() -> Vec<Drive> {
    let drives = spawn_blocking(klarsyn_winfs::drives).await;
    drives.unwrap_or_default()
}

/// Where a typed address leads.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Address {
    pub folder: String,
    /// The file in that folder, when the address was that of a file.
    pub name: Option<String>,
}

/// Nothing comes back for a place that only Explorer can show. It is open there by then.
#[tauri::command]
pub async fn go_to(typed: String) -> Result<Option<Address>, NotOpened> {
    let found = spawn_blocking(move || {
        let typed = expand(typed.trim().trim_matches('"'));
        if ["shell:", "::{", r"\\"]
            .iter()
            .any(|start| typed.starts_with(start))
        {
            open_in_explorer(&typed)?;
            return Ok(None);
        }
        address(&typed).map(Some)
    });
    let found = found.await;
    found.map_err(|error| NotOpened::Refused(error.to_string()))?
}

fn address(typed: &str) -> Result<Address, NotOpened> {
    // On its own the letter means the folder where a program is on that drive
    let typed = match typed.strip_suffix(':') {
        Some(letter) => format!(r"{letter}:\"),
        None => typed.to_owned(),
    };
    if !Path::new(&typed).is_absolute() {
        return Err(NotOpened::Gone);
    }
    let path = as_written(Path::new(&typed))?;
    let is_folder = fs::metadata(&path)?.is_dir();
    let (folder, name) = match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) if !is_folder => (folder, Some(name)),
        _ => (&*path, None),
    };
    Ok(Address {
        folder: folder.display().to_string(),
        name: name.map(|name| name.to_string_lossy().into_owned()),
    })
}

/// Puts in what stands between percent signs, such as `%TEMP%`. Unknown names stay as they are.
fn expand(typed: &str) -> String {
    let mut parts = typed.split('%');
    let mut expanded = parts.next().unwrap_or_default().to_owned();
    while let Some(name) = parts.next() {
        match (env::var(name), parts.clone().next()) {
            (Ok(value), Some(after)) => {
                expanded += &(value + after);
                parts.next();
            }
            _ => expanded += &format!("%{name}"),
        }
    }
    expanded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_address_leads_to_a_folder_or_to_a_file_in_it() {
        let folder = env::temp_dir().join(r"klarsyn-sandbox\address\Økonomi");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Budget 100%.txt"), "").unwrap();
        let find = |typed: &str| address(&expand(typed));

        let found = find(r"%TEMP%/klarsyn-sandbox/ADDRESS/økonomi/").unwrap();
        assert!(found.folder.ends_with(r"\klarsyn-sandbox\address\Økonomi"));
        assert_eq!(found.name, None);
        let file = find(r"%TEMP%\klarsyn-sandbox\address\økonomi\budget 100%.txt").unwrap();
        assert_eq!(file.folder, found.folder);
        assert_eq!(file.name.as_deref(), Some("Budget 100%.txt"));
        for drive in ["c:", "C:\\", "c:/"] {
            assert_eq!(find(drive).unwrap().folder, r"C:\");
        }
        for nowhere in [
            "",
            "Documents",
            r"C:\not there",
            r"C:relative",
            "%NOT_THERE%",
        ] {
            assert_eq!(find(nowhere), Err(NotOpened::Gone), "{nowhere}");
        }
        assert!(find(r"C:\Win*").is_err());
    }

    #[test]
    fn names_between_percent_signs_are_filled_in() {
        let windows = env::var("windir").unwrap();
        assert_eq!(expand("%windir%\\a %b"), format!("{windows}\\a %b"));
        for same in ["", "100%", "%%", "a%not there%b"] {
            assert_eq!(expand(same), same);
        }
    }
}
