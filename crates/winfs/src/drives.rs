//! The drives, for the sidebar.

use std::path::Path;

use serde::Serialize;
use windows::{
    Win32::{
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        },
        System::{
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode},
            WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
        },
    },
    core::HSTRING,
};

use crate::shell::{on_shell_thread, shown_name};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Drive {
    /// Such as `C:\`.
    pub path: String,
    /// What Windows calls it, without the letter.
    pub name: String,
    pub is_removable: bool,
    /// In bytes.
    pub used: u64,
    pub total: u64,
}

/// All drives with something in them. Drives on the network can keep somebody waiting for a long
/// time, and Klarsyn doesn't have them yet.
pub fn drives() -> Vec<Drive> {
    let drives = on_shell_thread(|| {
        // SAFETY: this only says that no window should ask for a disk while this thread runs.
        let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
        // SAFETY: the call takes nothing and gives back a number.
        let known = unsafe { GetLogicalDrives() };
        let letters = ('A'..='Z').enumerate();
        let letters = letters.filter(|(bit, _)| known >> bit & 1 == 1);
        Ok(letters.filter_map(|(_, letter)| drive(letter)).collect())
    });
    drives.unwrap_or_default()
}

fn drive(letter: char) -> Option<Drive> {
    let path = format!(r"{letter}:\");
    let top = HSTRING::from(&path);
    let (mut free, mut total) = (0, 0);
    // SAFETY: the path ends with a zero, and both numbers are ours to fill in.
    let kind = unsafe {
        let kind = GetDriveTypeW(&top);
        if ![DRIVE_FIXED, DRIVE_REMOVABLE, DRIVE_CDROM, DRIVE_RAMDISK].contains(&kind) {
            return None;
        }
        // A card reader without a card
        GetVolumeInformationW(&top, None, None, None, None, None).ok()?;
        GetDiskFreeSpaceExW(&top, None, Some(&mut total), Some(&mut free)).ok()?;
        kind
    };
    let name = shown_name(Path::new(&path)).unwrap_or_default();
    Some(Drive {
        name: name.replace(&format!("({letter}:)"), "").trim().to_owned(),
        path,
        is_removable: kind == DRIVE_REMOVABLE,
        used: total.saturating_sub(free),
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drive_with_windows_is_there() {
        let windows = std::env::var("SystemDrive").unwrap() + "\\";
        let drives = drives();
        let drive = drives.iter().find(|drive| drive.path == windows).unwrap();
        assert!(
            !drive.name.is_empty() && !drive.name.contains(':'),
            "{drive:?}"
        );
        assert!(drive.used > 1 << 30 && drive.total > drive.used);
        assert!(!drive.is_removable);
    }
}
