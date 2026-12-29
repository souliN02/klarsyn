//! What the user has chosen, kept in one small file.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use klarsyn_winfs::{explorer_shows_hidden_files, usual_folders};
use serde::{Deserialize, Serialize};

use crate::list::Sorting;

const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    En,
    Da,
}

/// A tab, the way it comes back after a restart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Tab {
    /// One for every pane, from left to right.
    pub folders: Vec<String>,
    /// The pane that the keys go to.
    pub active: usize,
}

impl Tab {
    fn with(folder: String) -> Self {
        Self {
            folders: vec![folder],
            active: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
// A setting that isn't in the file yet gets its usual value
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub language: Language,
    /// The tabs that were open last.
    pub tabs: Vec<Tab>,
    /// Which of them was on the screen.
    pub tab: usize,
    /// The folder that was open last, in a file from before there were tabs.
    #[serde(skip_serializing)]
    #[cfg_attr(test, ts(skip))]
    folder: Option<String>,
    /// The folders in the sidebar.
    pub pinned: Vec<String>,
    pub folders_first: bool,
    pub hidden_files: bool,
    /// The folders that somebody has sorted in another way than by name.
    pub sorted: BTreeMap<String, Sorting>,
}

impl Default for Settings {
    fn default() -> Self {
        let usual = usual_folders();
        let [desktop, documents, _] = &usual;
        let first = documents.as_ref().or(desktop.as_ref());
        let first = first.map_or(Path::new(r"C:\"), |folder| folder);
        let pinned = usual.iter().flatten();
        Self {
            version: VERSION,
            language: Language::default(),
            tabs: vec![Tab::with(first.display().to_string())],
            tab: 0,
            folder: None,
            pinned: pinned.map(|folder| folder.display().to_string()).collect(),
            folders_first: true,
            hidden_files: explorer_shows_hidden_files(),
            sorted: BTreeMap::new(),
        }
    }
}

/// The settings, and whether the file with the old ones was damaged and put aside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Loaded {
    pub settings: Settings,
    pub was_broken: bool,
}

pub fn load(folder: &Path) -> Loaded {
    let settings = fs::read(file(folder)).map(|bytes| serde_json::from_slice(&bytes));
    let was_broken = match settings {
        Ok(Ok(settings)) => {
            let mut settings: Settings = settings;
            if let Some(folder) = settings.folder.take() {
                settings.tabs = vec![Tab::with(folder)];
            }
            return Loaded {
                settings,
                was_broken: false,
            };
        }
        // Kept, so nothing that somebody chose is lost without a trace
        Ok(Err(_)) => fs::rename(file(folder), folder.join("settings.broken.json")).is_ok(),
        Err(_) => false, // there is none yet
    };
    Loaded {
        settings: Settings::default(),
        was_broken,
    }
}

/// Writes a new file beside the old one, so there is always a whole one.
pub fn save(folder: &Path, settings: &Settings) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let new = folder.join("settings.new.json");
    fs::write(&new, serde_json::to_vec_pretty(settings)?)?;
    fs::rename(new, file(folder))
}

fn file(folder: &Path) -> PathBuf {
    folder.join("settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_and_broken_ones_are_kept() {
        let folder = std::env::temp_dir().join(r"klarsyn-sandbox\settings");
        let _ = fs::remove_dir_all(&folder);
        let loaded = |settings: &Settings, was_broken| Loaded {
            settings: settings.clone(),
            was_broken,
        };
        assert_eq!(load(&folder), loaded(&Settings::default(), false));

        let danish = Settings {
            language: Language::Da,
            ..Settings::default()
        };
        save(&folder, &danish).unwrap();
        assert_eq!(load(&folder), loaded(&danish, false));

        fs::write(folder.join("settings.json"), "{\"version\":1,").unwrap();
        assert_eq!(load(&folder), loaded(&Settings::default(), true));
        assert_eq!(load(&folder), loaded(&Settings::default(), false));
        let kept = fs::read_to_string(folder.join("settings.broken.json")).unwrap();
        assert_eq!(kept, "{\"version\":1,");

        // From before folders could be opened. Nothing of it may get lost
        let old = r#"{ "version": 1, "language": "da" }"#;
        fs::write(folder.join("settings.json"), old).unwrap();
        assert_eq!(load(&folder), loaded(&danish, false));
        assert!(!danish.pinned.is_empty() && danish.folders_first);

        // And from before there were tabs
        let old = r#"{ "version": 1, "language": "da", "folder": "C:\\Windows" }"#;
        fs::write(folder.join("settings.json"), old).unwrap();
        let mut one_tab = danish;
        one_tab.tabs = vec![Tab::with(r"C:\Windows".into())];
        assert_eq!(load(&folder), loaded(&one_tab, false));
        one_tab.tabs.push(Tab {
            folders: vec![r"C:\Users".into(), r"C:\".into()],
            active: 1,
        });
        one_tab.tab = 1;
        save(&folder, &one_tab).unwrap();
        assert_eq!(load(&folder), loaded(&one_tab, false));
        fs::remove_dir_all(&folder).unwrap();
    }
}
