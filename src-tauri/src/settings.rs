//! What the user has chosen, kept in one small file.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    En,
    Da,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Settings {
    pub version: u32,
    pub language: Language,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: VERSION,
            language: Language::default(),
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
        fs::remove_dir_all(&folder).unwrap();
    }
}
