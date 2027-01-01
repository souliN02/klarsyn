//! Our own changes to files and folders. Every name and every length works, links stay links, and
//! nothing is ever overwritten. The rest is done by Windows' engine, see `engine.rs`.

use std::{
    ffi::c_void,
    fs::{self, Metadata, OpenOptions},
    io::{self, ErrorKind},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            COPY_FILE_COPY_SYMLINK, COPY_FILE_FAIL_IF_EXISTS, COPYPROGRESSROUTINE_PROGRESS,
            CopyFileExW, CreateDirectoryExW, DELETE, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_DIRECTORY,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_WRITE_DATA, LPPROGRESS_ROUTINE_CALLBACK_REASON, MOVE_FILE_FLAGS, MoveFileExW,
            PROGRESS_CANCEL, PROGRESS_CONTINUE,
        },
    },
    core::HSTRING,
};

use crate::{
    engine,
    error::FileError,
    folder::exactly,
    look::{fits, inside, size},
    sandbox,
};

/// How far something is, for the thread that shows it. Copies of this are the same one.
#[derive(Clone, Debug, Default)]
pub struct Progress(Arc<Counts>);

#[derive(Debug, Default)]
struct Counts {
    files: AtomicU64,
    bytes: AtomicU64,
    is_stopped: AtomicBool,
}

impl Progress {
    /// How many files and bytes are done. Files and folders are counted the way `measure` does.
    pub fn done(&self) -> (u64, u64) {
        (self.0.files.load(Relaxed), self.0.bytes.load(Relaxed))
    }

    pub fn stop(&self) {
        self.0.is_stopped.store(true, Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.is_stopped.load(Relaxed)
    }

    pub(crate) fn go_on(&self) -> Result<(), FileError> {
        if self.is_stopped() {
            return Err(FileError::Stopped);
        }
        Ok(())
    }

    pub(crate) fn add(&self, files: u64, bytes: u64) {
        self.0.files.fetch_add(files, Relaxed);
        self.0.bytes.fetch_add(bytes, Relaxed);
    }
}

/// Something in a folder that stayed behind while the rest went on.
#[derive(Debug)]
pub struct LeftOut {
    pub path: PathBuf,
    pub why: FileError,
}

impl LeftOut {
    pub(crate) fn new(path: &Path, why: impl Into<FileError>) -> Self {
        Self {
            path: path.to_owned(),
            why: why.into(),
        }
    }
}

/// Copies a file, a link, or a folder with everything in it. `to` is the full new path, and nothing
/// may be there. A link becomes a link to the same place.
///
/// After an error there is nothing at `to`. Otherwise it is there, without what was left out. That
/// is also so after a stop in the middle of a folder.
pub fn copy(from: &Path, to: &Path, progress: &Progress) -> Result<Vec<LeftOut>, FileError> {
    sandbox::check(to)?;
    let data = fs::symlink_metadata(exactly(from))?;
    check_free(to)?;
    check_into_itself(from, &data, to)?;
    progress.go_on()?;
    let first = copy_one(from, to, &data, progress);
    if matches!(first, Err(FileError::Forbidden)) {
        // Windows also says this when another program has just made a folder there
        check_free(to)?;
        if engine_can_copy(from, to, progress) {
            return engine::copy(from, to, progress);
        }
    }
    first?;
    let mut left_out = Vec::new();
    if data.is_dir() {
        let unread = inside(from, progress, |path, data| {
            let copied = copy_one(path, &place_in(path, from, to), data, progress);
            let is_there = copied.is_ok();
            left_out.extend(copied.err().map(|why| LeftOut::new(path, why)));
            is_there
        });
        left_out.extend(unread);
    }
    Ok(left_out)
}

/// Windows' engine would put an empty folder in the place of a link, and it doesn't find some names.
fn engine_can_copy(from: &Path, to: &Path, progress: &Progress) -> bool {
    let is_right = |path: &Path, data: &Metadata| {
        fits(path) && fits(&place_in(path, from, to)) && !data.is_symlink()
    };
    everything(from, progress).is_ok_and(|(all, unread)| {
        unread.is_empty() && all.iter().all(|(path, data)| is_right(path, data))
    })
}

/// Where something in the folder `from` comes in the folder `to`.
fn place_in(path: &Path, from: &Path, to: &Path) -> PathBuf {
    match path.strip_prefix(from) {
        Ok(rest) if rest != Path::new("") => to.join(rest),
        _ => to.to_owned(),
    }
}

/// Only the file, the link or the folder itself, without what is in it.
fn copy_one(from: &Path, to: &Path, data: &Metadata, progress: &Progress) -> Result<(), FileError> {
    if !is_folder(data) {
        return copy_file(from, to, size(data), progress);
    }
    // SAFETY: both paths end with a zero.
    unsafe { CreateDirectoryExW(&wide(from), &wide(to), None)? };
    progress.add(1, 0);
    Ok(())
}

struct Copying<'a> {
    progress: &'a Progress,
    size: u64,
    /// How much of this file is in `progress`.
    counted: u64,
}

fn copy_file(from: &Path, to: &Path, size: u64, progress: &Progress) -> Result<(), FileError> {
    let mut copying = Copying {
        progress,
        size,
        counted: 0,
    };
    let data: *mut Copying = &mut copying;
    // SAFETY: both paths end with a zero. Windows only gives `data` back to `while_copying`, on this
    // thread and before the call is over.
    let copied = unsafe {
        CopyFileExW(
            &wide(from),
            &wide(to),
            Some(while_copying),
            Some(data.cast_const().cast()),
            None,
            COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_COPY_SYMLINK,
        )
    };
    match copied {
        Ok(()) => progress.add(1, size - copying.counted),
        // Windows has deleted what there was of it
        Err(_) => _ = progress.0.bytes.fetch_sub(copying.counted, Relaxed),
    }
    Ok(copied?)
}

/// Windows calls this for every piece of a file.
unsafe extern "system" fn while_copying(
    _: i64,
    copied: i64,
    _: i64,
    _: i64,
    _: u32,
    _: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _: HANDLE,
    _: HANDLE,
    data: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    // SAFETY: this is the `data` from `copy_file`, and nobody else uses it during the call.
    let copying = unsafe { &mut *data.cast_mut().cast::<Copying>() };
    // What Windows has copied can be more than the size, such as the mark of a file from the web
    let copied = (copied as u64).clamp(copying.counted, copying.size);
    copying.progress.add(0, copied - copying.counted);
    copying.counted = copied;
    if copying.progress.is_stopped() {
        PROGRESS_CANCEL
    } else {
        PROGRESS_CONTINUE
    }
}

/// Copies to another drive, and then deletes the original. When something was left out, can't be
/// deleted or was changed in the meantime, that is given back and the original stays whole.
///
/// After an error the original can be gone in part, but then the whole copy is there.
pub(crate) fn move_by_copying(
    from: &Path,
    to: &Path,
    progress: &Progress,
) -> Result<Vec<LeftOut>, FileError> {
    sandbox::check(from)?;
    let mut left_out = copy(from, to, progress)?;
    if !left_out.is_empty() {
        return Ok(left_out);
    }
    let (all, unread) = everything(from, progress)?;
    left_out.extend(unread);
    for (path, _) in &all {
        if let Err(why) = progress.go_on() {
            left_out.push(LeftOut::new(path, why));
            break;
        }
        let checked = check_copy(path, &place_in(path, from, to));
        left_out.extend(checked.err().map(|why| LeftOut::new(path, why)));
    }
    if left_out.is_empty() {
        // It was counted when it was copied, and it is too late to stop
        delete_all(&all, &Progress::default())?;
    }
    Ok(left_out)
}

/// Whether the original can go: nobody has it open, and the copy is the same. A long copy gives
/// other programs the time to change a file, or to put a new one in the folder.
fn check_copy(original: &Path, copy: &Path) -> Result<(), FileError> {
    let open = |access: FILE_ACCESS_RIGHTS| {
        OpenOptions::new()
            .access_mode(access.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(exactly(original))
            .map_err(FileError::from)
    };
    // A program that is running can't be deleted, and Windows only says so to who wants to write
    if let Err(FileError::InUse) = open(FILE_WRITE_DATA) {
        return Err(FileError::InUse);
    }
    let original = open(DELETE | FILE_READ_ATTRIBUTES)?.metadata()?;
    let copy = fs::symlink_metadata(exactly(copy)).map_err(|_| FileError::InUse)?;
    let apart = original.last_write_time().abs_diff(copy.last_write_time());
    // A USB stick rounds the date, and can be up to two seconds off
    let is_rounded = copy.last_write_time() % 100_000 == 0 && apart <= 20_000_000;
    let is_same_date = !original.is_file() || apart == 0 || is_rounded;
    let is_same_kind = original.file_type() == copy.file_type();
    if !is_same_kind || !is_same_date || size(&original) != size(&copy) {
        return Err(FileError::InUse);
    }
    Ok(())
}

/// Gives a file or folder another name in the folder that it is in. Nothing is overwritten, and only
/// changing capitals works.
pub fn rename(from: &Path, to: &Path) -> Result<(), FileError> {
    sandbox::check(from)?;
    sandbox::check(to)?;
    if from.parent() != to.parent() {
        return Err(FileError::BadName);
    }
    or_engine(rename_exactly(from, to), from, || engine::rename(from, to))
}

/// It keeps the permissions that it has, also in another folder on the same drive.
pub(crate) fn rename_exactly(from: &Path, to: &Path) -> Result<(), FileError> {
    check_name(to)?;
    // SAFETY: both paths end with a zero. Without a flag Windows doesn't overwrite anything.
    unsafe { MoveFileExW(&wide(from), &wide(to), MOVE_FILE_FLAGS(0)) }.map_err(FileError::from)
}

pub fn make_folder(path: &Path) -> Result<(), FileError> {
    sandbox::check(path)?;
    check_free(path)?;
    let made = fs::create_dir(exactly(path)).map_err(FileError::from);
    or_engine(made, path, || engine::make(path, true))
}

/// Makes an empty file.
pub fn make_file(path: &Path) -> Result<(), FileError> {
    sandbox::check(path)?;
    check_free(path)?;
    let made = fs::File::create_new(exactly(path)).map_err(FileError::from);
    or_engine(made.map(drop), path, || {
        // As in `copy`
        check_free(path)?;
        engine::make(path, false)
    })
}

/// Deletes a folder, but only when nothing is in it. Windows' engine isn't asked when this is
/// refused, because it would also delete what somebody has put in the folder by then.
pub fn remove_empty(folder: &Path) -> Result<(), FileError> {
    sandbox::check(folder)?;
    let data = fs::symlink_metadata(exactly(folder))?;
    // A link to a folder would go as well, whatever is in that folder
    if !data.is_dir() {
        return Err(FileError::Windows(ErrorKind::NotADirectory.into()));
    }
    Ok(remove_folder(folder, &data)?)
}

/// Removes an empty folder, or a link to a folder. Windows refuses that when it is read-only, and
/// those are everywhere, because every folder with its own icon is.
#[expect(clippy::permissions_set_readonly_false, reason = "it warns about Unix")]
fn remove_folder(folder: &Path, data: &Metadata) -> io::Result<()> {
    let (folder, mut rights) = (exactly(folder), data.permissions());
    if !rights.readonly() {
        return fs::remove_dir(folder);
    }
    rights.set_readonly(false);
    fs::set_permissions(&folder, rights)?;
    let removed = fs::remove_dir(&folder);
    if removed.is_err() {
        let _ = fs::set_permissions(&folder, data.permissions());
    }
    removed
}

/// Deletes a file, a link, or a folder with everything in it, for good. What a link leads to stays.
/// When something in a folder can't be deleted, the rest goes on and the first reason is given back.
pub fn delete(path: &Path, progress: &Progress) -> Result<(), FileError> {
    sandbox::check(path)?;
    let (all, mut unread) = everything(path, progress)?;
    progress.go_on()?;
    let deleted =
        delete_all(&all, progress).map_err(|why| unread.pop().map_or(why, |unread| unread.why));
    or_engine(deleted, path, || engine::delete(path, progress))
}

type Everything = (Vec<(PathBuf, Metadata)>, Vec<LeftOut>);

/// A file or folder and everything in it, and what couldn't be read.
fn everything(path: &Path, progress: &Progress) -> Result<Everything, FileError> {
    let data = fs::symlink_metadata(exactly(path))?;
    let is_folder = data.is_dir();
    let mut all = vec![(path.to_owned(), data)];
    let unread = if is_folder {
        inside(path, progress, |path, data| {
            all.push((path.to_owned(), data.clone()));
            true
        })
    } else {
        Vec::new()
    };
    Ok((all, unread))
}

/// The last one goes first, so a folder is empty when its turn comes. Only what is in the list goes,
/// so a file that somebody makes in the meantime stays, and so does its folder.
fn delete_all(all: &[(PathBuf, Metadata)], progress: &Progress) -> Result<(), FileError> {
    let mut done = Ok(());
    for (path, data) in all.iter().rev() {
        progress.go_on()?;
        let deleted = if is_folder(data) {
            remove_folder(path, data)
        } else {
            fs::remove_file(exactly(path))
        };
        match deleted {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                done = done.and(Err(error.into()));
            }
            _ => progress.add(1, size(data)),
        }
    }
    done
}

/// When Windows refuses something, its engine finds the real reason, such as an open file in the
/// folder. In a finished build it asks for admin rights if they would help.
fn or_engine(
    done: Result<(), FileError>,
    path: &Path,
    engine: impl FnOnce() -> Result<(), FileError>,
) -> Result<(), FileError> {
    match done {
        Err(FileError::Forbidden) if fits(path) => engine(),
        done => done,
    }
}

/// A new place must be empty.
pub(crate) fn check_free(to: &Path) -> Result<(), FileError> {
    check_name(to)?;
    match fs::symlink_metadata(exactly(to)) {
        Ok(_) => Err(FileError::Exists),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// From `ab:c` Windows would make a file `ab`, with something in it that no program shows. And when
/// Rust puts `a:b` after a folder, the folder is gone and `a:` is a drive.
fn check_name(path: &Path) -> Result<(), FileError> {
    match path.file_name() {
        Some(name) if path.is_absolute() && !name.to_string_lossy().contains(':') => Ok(()),
        _ => Err(FileError::BadName),
    }
}

/// Follows all links and short names, because a folder can be reached in many ways.
pub(crate) fn check_into_itself(from: &Path, data: &Metadata, to: &Path) -> Result<(), FileError> {
    let Some(into) = to.parent().filter(|_| data.is_dir()) else {
        return Ok(());
    };
    if fs::canonicalize(exactly(into))?.starts_with(fs::canonicalize(exactly(from))?) {
        return Err(FileError::IntoItself);
    }
    Ok(())
}

/// A link to a folder is one too.
fn is_folder(data: &Metadata) -> bool {
    data.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0
}

fn wide(path: &Path) -> HSTRING {
    HSTRING::from(exactly(path).as_path())
}

#[cfg(test)]
mod tests {
    use std::{
        process::{Command, Stdio},
        thread,
    };

    use super::*;
    use crate::{
        measure, sandbox,
        testing::{self, *},
    };

    /// A folder with every kind of name, file and link. The links lead to `outside` and to the
    /// folder itself.
    fn everything_odd(folder: &Path, outside: &Path) {
        for name in [
            "nul",
            "aux.txt",
            "dot.",
            "space ",
            "Økonomi 😀.txt",
            "empty",
            "fixed",
            "web",
        ] {
            write(&folder.join(name), name.trim_start_matches("empty"));
        }
        write(&folder.join("web:Zone.Identifier"), "ZoneId=3");
        set_attributes(&folder.join("fixed"), &["+r", "+h"]);
        write(
            &folder
                .join("folder.")
                .join("x".repeat(150))
                .join("y".repeat(150)),
            "deep",
        );
        fs::create_dir(folder.join("hidden")).unwrap();
        set_attributes(&folder.join("hidden"), &["+r", "+h"]);
        write(&outside.join("keep.txt"), "keep");
        junction(&folder.join("link"), outside);
        junction(&folder.join("dead link"), &outside.join("not there"));
        junction(&folder.join("hidden").join("up"), folder);
    }

    /// Stops when `is_time` says so, while `work` is going on.
    fn stopped<T>(
        progress: &Progress,
        is_time: fn((u64, u64)) -> bool,
        work: impl FnOnce() -> T,
    ) -> T {
        thread::scope(|scope| {
            scope.spawn(|| {
                while !is_time(progress.done()) {
                    thread::yield_now();
                }
                progress.stop();
            });
            work()
        })
    }

    #[test]
    fn a_copy_has_everything_that_the_original_has() {
        let folder = sandbox("copy");
        let (from, to, outside) = (folder.join("from"), folder.join("to"), folder.join("out"));
        everything_odd(&from, &outside);
        let (before, beside) = (tree(&from), tree(&outside));
        let progress = Progress::default();
        let left_out = copy(&from, &to, &progress).unwrap();
        assert!(left_out.is_empty(), "{left_out:?}");
        assert_eq!(tree(&to), before);
        assert_eq!(read(&to.join("web:Zone.Identifier")), "ZoneId=3");
        let all = measure(&from, &Progress::default());
        assert_eq!(progress.done(), (all.files, all.bytes));
        assert_eq!(all.files, 16);

        // Every one of them on its own
        let alone = folder.join("alone");
        fs::create_dir(&alone).unwrap();
        for name in before.keys().filter(|name| name.components().count() == 1) {
            let left_out = copy(&from.join(name), &alone.join(name), &progress).unwrap();
            assert!(left_out.is_empty(), "{left_out:?}");
        }
        assert_eq!(tree(&alone), before);
        assert_eq!((tree(&from), tree(&outside)), (before, beside));
    }

    #[test]
    fn nothing_is_overwritten() {
        let folder = sandbox("exists");
        let (new, old, full) = (folder.join("new"), folder.join("old"), folder.join("full"));
        write(&new, "new");
        write(&old, "old");
        write(&full.join("a.txt"), "a");
        junction(&folder.join("dead link"), &folder.join("nowhere"));
        let before = tree(&folder);
        let none = Progress::default();
        let exists = |done: Result<(), FileError>| {
            assert!(matches!(done, Err(FileError::Exists)), "{done:?}");
        };
        for taken in [&old, &full, &folder.join("dead link"), &folder.join("OLD")] {
            exists(copy(&new, taken, &none).map(drop));
            exists(copy(&full, taken, &none).map(drop));
            exists(rename(&new, taken));
            exists(make_file(taken));
            exists(make_folder(taken));
            // As when another program takes the name right after our own check
            for from in [&new, &full] {
                let data = fs::symlink_metadata(from).unwrap();
                assert!(copy_one(from, taken, &data, &none).is_err());
            }
        }
        exists(copy(&new, &new, &none).map(drop));
        assert_eq!(tree(&folder), before);
    }

    #[test]
    fn a_folder_cannot_be_copied_into_itself() {
        let folder = sandbox("into itself");
        let long_name = folder.join("a folder with a long name");
        write(&long_name.join("sub").join("a.txt"), "a");
        junction(&folder.join("way in"), &long_name.join("sub"));
        let before = tree(&folder);
        // Such as `AFOLDE~1`, on a drive that still makes short names
        let list = run(
            "cmd",
            &["/d", "/c", "dir", "/x", &folder.display().to_string()],
        );
        let short = list.split_whitespace().find(|word| word.contains('~'));
        let short = folder.join(short.unwrap_or("a folder with a long name"));
        let none = Progress::default();
        for into in [
            &long_name,
            &long_name.join("sub"),
            &folder.join("way in"),
            &short,
        ] {
            let done = copy(&long_name, &into.join("new"), &none);
            assert!(
                matches!(done, Err(FileError::IntoItself)),
                "{into:?} {done:?}"
            );
        }
        assert_eq!(tree(&folder), before);
        // Beside it is fine, also when the names begin in the same way, and so is a link to it
        copy(
            &long_name,
            &folder.join("a folder with a long name (2)"),
            &none,
        )
        .unwrap();
        copy(&folder.join("way in"), &long_name.join("link"), &none).unwrap();
    }

    #[test]
    fn what_is_in_use_is_left_out_and_named() {
        let folder = sandbox("in use");
        let (from, to) = (folder.join("from"), folder.join("to"));
        for name in ["a.txt", "open.txt", "z.txt"] {
            write(&from.join("sub").join(name), name);
        }
        let open = from.join("sub").join("open.txt");
        let nobody_else = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&open)
            .unwrap();
        let none = Progress::default();
        let left_out = copy(&from, &to, &none).unwrap();
        assert!(
            matches!(&left_out[..], [LeftOut { path, why: FileError::InUse }] if *path == open)
        );
        assert_eq!(read(&to.join("sub").join("z.txt")), "z.txt");
        assert!(!is_there(&to.join("sub").join("open.txt")));
        let alone = copy(&open, &folder.join("alone.txt"), &none);
        assert!(matches!(alone, Err(FileError::InUse)), "{alone:?}");
        assert!(!is_there(&folder.join("alone.txt")));

        // Windows only says "access denied" about the folder, and its engine knows better
        let renamed = rename(&from, &folder.join("new"));
        assert!(matches!(renamed, Err(FileError::InUse)), "{renamed:?}");
        let deleted = delete(&from, &none);
        assert!(matches!(deleted, Err(FileError::InUse)), "{deleted:?}");
        drop(nobody_else);
        let left = [PathBuf::from("sub"), Path::new("sub").join("open.txt")];
        assert!(tree(&from).into_keys().eq(left));
    }

    #[test]
    fn a_stop_in_the_middle_leaves_no_half_file() {
        let folder = sandbox("stop");
        let (large, to) = (folder.join("large"), folder.join("to"));
        fs::File::create(&large).unwrap().set_len(1 << 30).unwrap();
        let progress = Progress::default();
        let done = stopped(
            &progress,
            |(_, bytes)| bytes > 0,
            || copy(&large, &to, &progress),
        );
        assert!(matches!(done, Err(FileError::Stopped)), "{done:?}");
        assert!(!is_there(&to));
        assert_eq!(progress.done(), (0, 0));

        // In a folder, what was finished stays
        let many = folder.join("many");
        (0..2000).for_each(|n| write(&many.join(format!("{n}.txt")), "small"));
        let progress = Progress::default();
        let done = stopped(
            &progress,
            |(files, _)| files > 3,
            || copy(&many, &to, &progress),
        );
        let left_out = done.unwrap();
        let is_stop = |left: &LeftOut| matches!(left.why, FileError::Stopped);
        assert!(
            !left_out.is_empty() && left_out.iter().all(is_stop),
            "{left_out:?}"
        );
        let copied = tree(&to);
        assert!((3..2000).contains(&copied.len()), "{}", copied.len());
        assert_eq!(progress.done().0, 1 + copied.len() as u64);
        let original = tree(&many);
        assert!(copied.iter().all(|(name, what)| original[name] == *what));

        // And what was stopped before it began isn't there at all
        let none = copy(&many, &folder.join("new"), &progress);
        assert!(matches!(none, Err(FileError::Stopped)), "{none:?}");
        assert!(!is_there(&folder.join("new")));
        let deleted = delete(&many, &progress);
        assert!(matches!(deleted, Err(FileError::Stopped)), "{deleted:?}");
        assert_eq!(tree(&many), original);
    }

    #[test]
    fn deleting_for_good_takes_everything_but_what_a_link_leads_to() {
        let folder = sandbox("delete");
        let (from, outside) = (folder.join("from"), folder.join("out"));
        everything_odd(&from, &outside);
        let beside = tree(&outside);
        junction(&folder.join("alone"), &outside);
        let all = measure(&from, &Progress::default());
        let progress = Progress::default();
        delete(&from, &progress).unwrap();
        assert_eq!(progress.done(), (all.files, all.bytes));
        for name in ["nul", "fixed"] {
            write(&folder.join(name), name);
        }
        set_attributes(&folder.join("fixed"), &["+r"]);
        for name in ["alone", "nul", "fixed"] {
            delete(&folder.join(name), &progress).unwrap();
        }
        assert!(
            tree(&folder)
                .into_keys()
                .eq(["out".into(), Path::new("out").join("keep.txt")])
        );
        assert_eq!(tree(&outside), beside);
        let gone = delete(&from, &progress);
        assert!(matches!(gone, Err(FileError::Gone)), "{gone:?}");
    }

    #[test]
    fn new_names_work_with_every_length() {
        let folder = sandbox("names");
        let deep = folder.join("a".repeat(150)).join("b".repeat(150));
        fs::create_dir_all(testing::long(&deep)).unwrap();
        for name in ["plain.txt", "nul", "dot.", "Økonomi"] {
            let (file, sub) = (deep.join(name), deep.join(format!("sub {name}")));
            make_file(&file).unwrap();
            make_folder(&sub).unwrap();
            rename(&file, &sub.with_file_name("RENAMED")).unwrap();
            // Only the capitals
            rename(&deep.join("RENAMED"), &deep.join("renamed")).unwrap();
            assert!(tree(&deep).contains_key(Path::new("renamed")));
            delete(&deep.join("renamed"), &Progress::default()).unwrap();
            remove_empty(&sub).unwrap();
        }
        assert!(tree(&deep).is_empty());

        let bad = |done: Result<(), FileError>| {
            assert!(matches!(done, Err(FileError::BadName)), "{done:?}");
        };
        write(&deep.join("a.txt"), "a");
        let before = tree(&deep);
        for name in ["new:part", "what?", "a*b", "a|b"] {
            bad(make_file(&deep.join(name)));
            bad(make_folder(&deep.join(name)));
            bad(rename(&deep.join("a.txt"), &deep.join(name)));
            bad(copy(&deep.join("a.txt"), &deep.join(name), &Progress::default()).map(drop));
        }
        bad(rename(&deep.join("a.txt"), &folder.join("a.txt")));
        assert_eq!(tree(&deep), before);
        let gone = make_file(&folder.join("gone").join("a.txt"));
        assert!(matches!(gone, Err(FileError::Gone)), "{gone:?}");
    }

    #[test]
    fn only_an_empty_folder_is_removed() {
        let folder = sandbox("empty");
        let (empty, full) = (folder.join("empty"), folder.join("full"));
        fs::create_dir(&empty).unwrap();
        set_attributes(&empty, &["+r"]);
        write(&full.join("a.txt"), "a");
        junction(&folder.join("link"), &full);
        let full_before = tree(&full);
        remove_empty(&empty).unwrap();
        assert!(!is_there(&empty));
        for other in ["full", "link", r"full\a.txt", "gone"] {
            assert!(remove_empty(&folder.join(other)).is_err(), "{other}");
        }
        assert!(is_there(&folder.join("link")));
        assert_eq!(tree(&full), full_before);
    }

    #[test]
    fn a_move_by_copying_only_deletes_what_was_copied() {
        let folder = sandbox("move by copying");
        let (from, to, outside) = (folder.join("from"), folder.join("to"), folder.join("out"));
        everything_odd(&from, &outside);
        let (before, beside) = (tree(&from), tree(&outside));
        let all = measure(&from, &Progress::default());
        let progress = Progress::default();
        assert!(move_by_copying(&from, &to, &progress).unwrap().is_empty());
        assert_eq!(progress.done(), (all.files, all.bytes));
        assert!(!is_there(&from));
        assert_eq!((tree(&to), tree(&outside)), (before.clone(), beside));

        // Somebody reads this one, and a program is running. They can be copied, and not deleted
        let held = hold(&to.join("web"));
        let program = to.join("ping.exe");
        fs::copy(r"C:\Windows\System32\ping.exe", &program).unwrap();
        let mut running = Command::new(&program)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let before = tree(&to);
        let left_out = move_by_copying(&to, &from, &Progress::default());
        let deleted = delete(&program, &Progress::default());
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(matches!(deleted, Err(FileError::InUse)), "{deleted:?}");
        let left_out = left_out.unwrap();
        assert!(
            left_out
                .iter()
                .all(|left| matches!(left.why, FileError::InUse)),
            "{left_out:?}"
        );
        let mut names: Vec<_> = left_out.iter().map(|left| left.path.as_path()).collect();
        names.sort();
        assert_eq!(names, [program, to.join("web")]);
        assert_eq!(tree(&to), before);
        drop(held);
    }

    #[test]
    fn what_changes_during_a_long_move_is_not_lost() {
        let folder = sandbox("long move");
        let (from, to) = (folder.join("from"), folder.join("to"));
        write(&from.join("a.txt"), "old");
        // It comes after the other one, and takes long enough to change something
        fs::File::create(from.join("z.bin"))
            .unwrap()
            .set_len(1 << 28)
            .unwrap();
        let progress = Progress::default();
        let left_out = thread::scope(|scope| {
            scope.spawn(|| {
                while progress.done().1 <= 3 {
                    thread::yield_now();
                }
                write(&from.join("a.txt"), "new");
                write(&from.join("late.txt"), "late");
            });
            move_by_copying(&from, &to, &progress).unwrap()
        });
        let mut names: Vec<_> = left_out.iter().map(|left| left.path.as_path()).collect();
        names.sort();
        assert_eq!(names, [from.join("a.txt"), from.join("late.txt")]);
        assert_eq!(
            read(&from.join("a.txt")) + &read(&from.join("late.txt")),
            "newlate"
        );
        assert!(is_there(&from.join("z.bin")));
        delete(&folder, &Progress::default()).unwrap();
    }

    #[test]
    #[ignore = "symbolic links need admin rights, or Windows' developer mode"]
    fn symbolic_links_stay_links() {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        let folder = sandbox("symbolic");
        let (from, to, outside) = (folder.join("from"), folder.join("to"), folder.join("out"));
        write(&outside.join("keep.txt"), "keep");
        fs::create_dir(&from).unwrap();
        symlink_file(outside.join("keep.txt"), from.join("file")).unwrap();
        symlink_dir(&outside, from.join("folder")).unwrap();
        symlink_file(outside.join("gone.txt"), from.join("dead")).unwrap();
        let (before, beside) = (tree(&from), tree(&outside));
        let none = Progress::default();
        assert!(copy(&from, &to, &none).unwrap().is_empty());
        assert_eq!(tree(&to), before);
        // Windows would follow this one, and make the file that it leads to
        for made in [
            make_file(&from.join("dead")),
            copy(&outside.join("keep.txt"), &from.join("dead"), &none).map(drop),
        ] {
            assert!(matches!(made, Err(FileError::Exists)), "{made:?}");
        }
        assert!(
            move_by_copying(&from, &folder.join("new"), &none)
                .unwrap()
                .is_empty()
        );
        assert_eq!(tree(&folder.join("new")), before);
        delete(&to, &none).unwrap();
        assert_eq!(tree(&outside), beside);
    }
}
