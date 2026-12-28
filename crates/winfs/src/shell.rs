//! What Windows' own shell does for us: opening files, showing them in Explorer, and the names it
//! shows for its own folders. All of these can take a while, so never call them on the main thread.

use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    thread,
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE},
        Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject},
        },
        UI::{
            Shell::{
                IKnownFolderManager, ILFree, KF_FLAG_DEFAULT, KnownFolderManager,
                SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
                SHFILEINFOW, SHGFI_DISPLAYNAME, SHGetFileInfoW, SHGetKnownFolderPath,
                SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
            },
            WindowsAndMessaging::{SHOW_WINDOW_CMD, SW_HIDE, SW_SHOWNORMAL},
        },
    },
    core::{HSTRING, PCWSTR},
};

/// The longest path that every program understands.
const LONGEST: usize = 259;

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("it isn't there any more")]
    Gone,
    #[error("the path is too long for the program that opens it")]
    TooLong,
    #[error(transparent)]
    Windows(#[from] io::Error),
}

/// Opens a file with the program that Windows has for it, or a folder in Explorer.
pub fn open(path: &Path) -> Result<(), OpenError> {
    check(path)?;
    // Programs expect to start in the folder of the file, as they do from Explorer
    let folder = path.parent().unwrap_or(path);
    let show = if cfg!(test) { SW_HIDE } else { SW_SHOWNORMAL };
    let opened = on_shell_thread(|| {
        let process = execute(path.as_ref(), None, "", folder, show)?;
        // SAFETY: the handle was made just now and isn't used after this. There is none when the
        // file was given to a program that runs already.
        let _ = unsafe { CloseHandle(process) };
        Ok(())
    });
    unless_cancelled(opened).map_err(|error| match path.as_os_str().len() {
        0..=LONGEST => error.into(),
        _ => OpenError::TooLong,
    })
}

/// Opens the folder that this file or folder is in, and selects it there.
pub fn show_in_folder(path: &Path) -> Result<(), OpenError> {
    check(path)?;
    on_shell_thread(|| {
        let mut item = std::ptr::null_mut();
        // SAFETY: the path ends with a zero, and Windows' own list for it is given back at the end.
        unsafe {
            SHParseDisplayName(&HSTRING::from(path), None, &mut item, 0, None)?;
            let shown = SHOpenFolderAndSelectItems(item, None, 0);
            ILFree(Some(item));
            shown
        }
    })?;
    Ok(())
}

/// Runs one of our own programs without a window, after Windows has asked for admin rights.
pub(crate) fn run_as_admin(program: &Path, arguments: &str) -> io::Result<()> {
    let folder = program.parent().unwrap_or(program);
    unless_cancelled(run_and_wait(program, Some("runas"), arguments, folder))
}

/// It isn't a mistake when the user says no to Windows' question about admin rights.
fn unless_cancelled(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(error) if error.raw_os_error() == Some(ERROR_CANCELLED.0 as i32) => Ok(()),
        other => other,
    }
}

fn run_and_wait(
    program: &Path,
    verb: Option<&str>,
    arguments: &str,
    folder: &Path,
) -> io::Result<()> {
    let code = on_shell_thread(|| {
        let process = execute(program.as_ref(), verb, arguments, folder, SW_HIDE)?;
        let mut code = 1;
        // SAFETY: the process handle was made just now, and is closed only here.
        unsafe {
            WaitForSingleObject(process, INFINITE);
            let read = GetExitCodeProcess(process, &mut code);
            CloseHandle(process)?;
            read.map(|()| code)
        }
    })?;
    match code {
        0 => Ok(()),
        code => Err(io::Error::other(format!("it ended with code {code}"))),
    }
}

/// Only a full path of something that is there. Windows would also run commands and open websites.
fn check(path: &Path) -> Result<(), OpenError> {
    if !path.is_absolute() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    }
    // Otherwise Windows takes a dot off the end of a name and says that the file is gone
    match fs::symlink_metadata(exactly(path)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(OpenError::Gone),
        other => Ok(other.map(|_| ())?),
    }
}

/// The form of a path that Windows takes as it is, for long paths and names such as `nul`.
fn exactly(path: &Path) -> PathBuf {
    PathBuf::from(format!(r"\\?\{}", path.display()))
}

fn execute(
    file: &OsStr,
    verb: Option<&str>,
    arguments: &str,
    folder: &Path,
    show: SHOW_WINDOW_CMD,
) -> windows::core::Result<HANDLE> {
    let [file, verb, arguments] = [
        HSTRING::from(file),
        HSTRING::from(verb.unwrap_or_default()),
        HSTRING::from(arguments),
    ];
    let folder = HSTRING::from(folder);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // This thread ends right after the call, so everything must be done by then. The app says
        // itself what went wrong
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        lpDirectory: PCWSTR(folder.as_ptr()),
        nShow: show.0,
        ..Default::default()
    };
    if !verb.is_empty() {
        info.lpVerb = PCWSTR(verb.as_ptr());
    }
    // SAFETY: the size is right, and every text ends with a zero and lives until the call is over.
    unsafe { ShellExecuteExW(&mut info)? };
    Ok(info.hProcess)
}

/// A folder that Windows shows under another name, such as "Dokumenter" for `Documents`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownFolder {
    pub path: PathBuf,
    pub name: String,
}

/// All of Windows' own folders that have another name on the screen than on the disk.
pub fn shown_folders() -> io::Result<Vec<ShownFolder>> {
    on_shell_thread(|| {
        let mut ids = std::ptr::null_mut();
        let mut count = 0;
        // SAFETY: `ids` and `count` are ours to fill in. Windows made the list, and it is given
        // back right after it was copied.
        let ids = unsafe {
            let manager: IKnownFolderManager =
                CoCreateInstance(&KnownFolderManager, None, CLSCTX_INPROC_SERVER)?;
            manager.GetFolderIds(&mut ids, &mut count)?;
            let copy = std::slice::from_raw_parts(ids, count as usize).to_vec();
            CoTaskMemFree(Some(ids.cast()));
            copy
        };
        let mut folders: Vec<ShownFolder> = Vec::new();
        for id in ids {
            // Many of these are no real folders, or aren't on this computer
            // SAFETY: Windows made the text, and it is given back right after it was copied.
            let path = unsafe {
                let Ok(path) = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) else {
                    continue;
                };
                let copy = PathBuf::from(String::from_utf16_lossy(path.as_wide()));
                CoTaskMemFree(Some(path.0.cast()));
                copy
            };
            let (Some(name), Some(real)) = (shown_name(&path), path.file_name()) else {
                continue;
            };
            let same = name.to_lowercase() == real.to_string_lossy().to_lowercase();
            let known = folders.iter().any(|folder| folder.path == path);
            if !same && !known && path.is_dir() {
                folders.push(ShownFolder { path, name });
            }
        }
        Ok(folders)
    })
}

fn shown_name(path: &Path) -> Option<String> {
    let mut info = SHFILEINFOW::default();
    let size = size_of::<SHFILEINFOW>() as u32;
    let none = FILE_FLAGS_AND_ATTRIBUTES::default();
    // SAFETY: the path ends with a zero, and `info` has the size that the call is told.
    let found = unsafe {
        SHGetFileInfoW(
            &HSTRING::from(path),
            none,
            Some(&mut info),
            size,
            SHGFI_DISPLAYNAME,
        )
    };
    let name = info.szDisplayName;
    let name = String::from_utf16_lossy(name.split(|unit| *unit == 0).next()?);
    (found != 0 && !name.is_empty()).then_some(name)
}

/// The shell needs a thread that was set up for it, and that nobody else has set up differently.
fn on_shell_thread<T: Send>(
    work: impl FnOnce() -> windows::core::Result<T> + Send,
) -> io::Result<T> {
    let done = thread::scope(|scope| {
        let thread = scope.spawn(|| {
            // SAFETY: the thread is new, and gives this back before it ends.
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok()?
            };
            let done = work();
            // SAFETY: this belongs to the call above, and `work` has let go of everything.
            unsafe { CoUninitialize() };
            done
        });
        thread.join()
    });
    let done = done.map_err(|_| io::Error::other("Windows' shell crashed"))?;
    Ok(done?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder in the only place where tests may write.
    fn sandbox(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join("klarsyn-sandbox").join(name);
        let long = PathBuf::from(format!(r"\\?\{}", path.display()));
        let _ = fs::remove_dir_all(&long);
        fs::create_dir_all(&long).unwrap();
        path
    }

    fn program(path: &Path) {
        fs::create_dir_all(exactly(path.parent().unwrap())).unwrap();
        fs::copy(r"C:\Windows\System32\hostname.exe", exactly(path)).unwrap();
    }

    #[test]
    fn opens_files_with_odd_names() {
        let folder = sandbox("open");
        for name in [
            "plain",
            "Køkken på café",
            "with, comma & \"quotes\"",
            "aux",
            "%TEMP%",
        ] {
            let path = folder.join(name.replace('"', "'") + ".exe");
            program(&path);
            open(&path).unwrap();
        }
        // It depends on the program whether these can be opened. If not, there must be a reason
        let deep = folder
            .join("a".repeat(120))
            .join("b".repeat(120))
            .join("long.exe");
        program(&deep);
        assert!(matches!(open(&deep), Err(OpenError::TooLong)));
        let dot = folder.join("folder.").join("a.exe");
        program(&dot);
        assert!(matches!(open(&dot), Err(OpenError::Windows(_))));
    }

    #[test]
    fn only_what_is_there_is_opened() {
        let gone = sandbox("gone").join("gone.txt");
        assert!(matches!(open(&gone), Err(OpenError::Gone)));
        assert!(matches!(show_in_folder(&gone), Err(OpenError::Gone)));
        for other in [
            "",
            "hostname.exe",
            "https://example.com",
            "shell:Downloads",
            r"C:a.txt",
        ] {
            assert!(open(Path::new(other)).is_err(), "{other}");
        }
    }

    #[test]
    fn waits_for_a_program_and_says_when_it_failed() {
        let script = sandbox("ends").join("end.cmd");
        fs::write(&script, "exit %1").unwrap();
        let folder = script.parent().unwrap();
        let run = |code| run_and_wait(&script, None, code, folder);
        assert!(run("0").is_ok());
        assert_eq!(run("7").unwrap_err().to_string(), "it ended with code 7");
    }

    #[test]
    fn knows_the_folders_that_have_another_name_on_the_screen() {
        let folders = shown_folders().unwrap();
        // Every language calls this one something else than just "Documents"
        let public = std::env::var("PUBLIC").unwrap();
        let documents = Path::new(&public).join("Documents");
        let shown = folders.iter().find(|folder| folder.path == documents);
        assert_ne!(shown.unwrap().name, "Documents");
        assert!(folders.iter().all(|folder| folder.path.is_dir()));
    }
}
