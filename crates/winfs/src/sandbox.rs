//! The check that every change to a file goes through first. Never remove it or skip it.

use std::{
    fs, io,
    path::{Component, Path},
};

use crate::{error::FileError, folder::exactly};

/// Development builds may only change what is in `%TEMP%\klarsyn-sandbox`. Only `npm run release`
/// makes a build that works on real files.
pub(crate) fn check(path: &Path) -> Result<(), FileError> {
    // In every build. Without a name it is a whole drive, or something that ends in `..`
    if path.file_name().is_none() {
        return Err(FileError::BadName);
    }
    if cfg!(feature = "real-files") || is_inside(path)? {
        return Ok(());
    }
    let reason = "a development build only changes files in the sandbox";
    Err(FileError::Windows(io::Error::other(reason)))
}

/// Follows every link on the way, but not `path` itself. So a link in the sandbox can be deleted,
/// and nothing can be reached through it.
fn is_inside(path: &Path) -> io::Result<bool> {
    let is_odd = |part| matches!(part, Component::ParentDir | Component::CurDir);
    let Some(folder) = path.parent().filter(|_| path.is_absolute()) else {
        return Ok(false);
    };
    if path.components().any(is_odd) {
        return Ok(false);
    }
    let sandbox = std::env::temp_dir().join("klarsyn-sandbox");
    let sandbox = fs::canonicalize(exactly(&sandbox))?;
    Ok(fs::canonicalize(exactly(folder))?.starts_with(sandbox))
}

/// That every function asks this check is proven in `tests/sandbox.rs`. The paths here are never
/// given to a function that changes anything, because some of them lead to real files.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_drive_is_refused_in_every_build() {
        for drive in [r"C:\", "C:", r"\\?\C:\", r"C:\Windows\..", ""] {
            let checked = check(Path::new(drive));
            assert!(matches!(checked, Err(FileError::BadName)), "{drive}");
        }
    }

    #[cfg(not(feature = "real-files"))]
    #[test]
    fn only_what_is_in_the_sandbox_gets_through() {
        use crate::{sandbox, testing::junction};
        let inside = sandbox("only check");
        let itself = inside.parent().unwrap();
        fs::create_dir(inside.join("sub")).unwrap();
        junction(&inside.join("way out"), itself.parent().unwrap());
        junction(&inside.join("round"), itself);
        // A link out of the sandbox can go itself, and nothing in it
        for good in ["new", r"sub\new", "way out", r"round\new", "nul", "dot."] {
            assert!(check(&inside.join(good)).is_ok(), "{good}");
        }
        let bad = [
            r"way out\new",
            r"way out\klarsyn-sandbox",
            r"round\..\new",
            r"sub\..\new",
            "..",
            r"sub\..",
            r"gone\new",
        ];
        for bad in bad {
            assert!(check(&inside.join(bad)).is_err(), "{bad}");
        }
        let beside = itself.with_file_name("klarsyn-sandbox-2");
        for bad in [
            itself,
            &beside,
            Path::new("new"),
            Path::new(r"C:\"),
            Path::new(""),
        ] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
    }
}
