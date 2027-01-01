//! Our own changes to files and folders. Every name and every length works, links stay links, and
//! nothing is ever overwritten. The rest is done by Windows' engine, see `engine.rs`.

use std::{
    ffi::c_void,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, ErrorKind},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    slice::from_ref,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

use windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            COPY_FILE_COPY_SYMLINK, COPY_FILE_FAIL_IF_EXISTS, COPYPROGRESSROUTINE_PROGRESS,
            CopyFileExW, CreateDirectoryExW, DELETE, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_ARCHIVE,
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
            FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAGS_AND_ATTRIBUTES, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA,
            LPPROGRESS_ROUTINE_CALLBACK_REASON, MOVE_FILE_FLAGS, MoveFileExW, PROGRESS_CANCEL,
            PROGRESS_CONTINUE, SetFileAttributesW,
        },
    },
    core::HSTRING,
};

use crate::{
    admin::Admin,
    engine,
    error::FileError,
    folder::exactly,
    look::{Contents, fits, inside, size},
    sandbox,
};

/// How far something is, for the thread that shows it. Copies of this are the same one.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    counts: Arc<Counts>,
    /// One answer counts for all steps of a job.
    admin: Arc<Mutex<Admin>>,
}

#[derive(Debug, Default)]
struct Counts {
    files: AtomicU64,
    bytes: AtomicU64,
    /// What it is busy with.
    place: Mutex<PathBuf>,
    is_stopped: AtomicBool,
}

impl Progress {
    /// For a step that may not be stopped half way. It has the same admin rights as the others.
    pub fn alone(&self) -> Self {
        Self {
            counts: Arc::default(),
            admin: self.admin.clone(),
        }
    }

    /// The job is done. From here on it has no admin rights any more.
    pub fn end(&self) {
        *self.admin() = Admin::NotAsked;
    }

    pub(crate) fn admin(&self) -> MutexGuard<'_, Admin> {
        self.admin.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How many files and bytes are done. Files and folders are counted the way `measure` does.
    pub fn done(&self) -> (u64, u64) {
        let Counts { files, bytes, .. } = &*self.counts;
        (files.load(Relaxed), bytes.load(Relaxed))
    }

    /// The file that it is busy with. There is none before the first one.
    pub fn place(&self) -> PathBuf {
        self.lock_place().clone()
    }

    pub(crate) fn is_at(&self, path: &Path) {
        path.clone_into(&mut self.lock_place());
    }

    fn lock_place(&self) -> MutexGuard<'_, PathBuf> {
        let place = self.counts.place.lock();
        place.unwrap_or_else(PoisonError::into_inner)
    }

    pub fn stop(&self) {
        self.counts.is_stopped.store(true, Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.counts.is_stopped.load(Relaxed)
    }

    pub(crate) fn go_on(&self) -> Result<(), FileError> {
        if self.is_stopped() {
            return Err(FileError::Stopped);
        }
        Ok(())
    }

    pub(crate) fn add(&self, files: u64, bytes: u64) {
        self.counts.files.fetch_add(files, Relaxed);
        self.counts.bytes.fetch_add(bytes, Relaxed);
    }
}

/// Something that has come to a new place.
#[derive(Debug)]
pub struct Arrived {
    /// Where it is now. That is another name when a program took this one at the last moment.
    pub to: PathBuf,
    /// What stayed behind. When a file was moved and there is anything in here, it was only copied,
    /// and the original is still there, whole.
    pub left_out: Vec<LeftOut>,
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

/// Copies files, links, and folders with everything in them. Each of them gets a full new path, and
/// nothing may be there. A link becomes a link to the same place.
///
/// After an error there is nothing at the new place. Otherwise it is there, without what was left
/// out. That is also so after a stop in the middle of a folder.
pub fn copy_files(
    files: &[(PathBuf, PathBuf)],
    progress: &Progress,
) -> Vec<Result<Arrived, FileError>> {
    let copied = files.iter().map(|(from, to)| {
        let left_out = copy(from, to, progress)?;
        let to = to.clone();
        Ok(Arrived { to, left_out })
    });
    or_engine(
        files,
        copied.collect(),
        |(from, to)| can_engine_copy(from, to, progress),
        |files| engine::copy(files, progress),
    )
}

fn copy(from: &Path, to: &Path, progress: &Progress) -> Result<Vec<LeftOut>, FileError> {
    sandbox::check(to)?;
    let data = fs::symlink_metadata(exactly(from))?;
    check_free(to)?;
    check_into_itself(from, &data, to)?;
    progress.go_on()?;
    copy_one(from, to, &data, progress)?;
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
fn can_engine_copy(from: &Path, to: &Path, progress: &Progress) -> Result<(), FileError> {
    // Windows also refuses it when another program has just made a folder there
    check_free(to)?;
    let Contents { all, unread, .. } = Contents::of(from, progress)?;
    let is_right = |(path, data): &(PathBuf, Metadata)| {
        fits(path) && fits(&place_in(path, from, to)) && !data.is_symlink()
    };
    match unread.is_empty() && all.iter().all(is_right) {
        true => Ok(()),
        false => Err(FileError::Forbidden),
    }
}

/// When Windows refuses something, its engine finds the real reason, such as an open file in the
/// folder. In a finished build it also does what needs admin rights. `can` says why it isn't asked
/// about a file.
fn or_engine<F, T>(
    files: &[F],
    mut done: Vec<Result<T, FileError>>,
    can: impl Fn(&F) -> Result<(), FileError>,
    engine: impl FnOnce(&[&F]) -> Vec<Result<T, FileError>>,
) -> Vec<Result<T, FileError>> {
    let (mut refused, mut answers) = (Vec::new(), Vec::new());
    for (file, answer) in files.iter().zip(&mut done) {
        if matches!(answer, Err(FileError::Forbidden)) {
            match can(file) {
                Ok(()) => {
                    refused.push(file);
                    answers.push(answer);
                }
                Err(why) => *answer = Err(why),
            }
        }
    }
    for (answer, again) in answers.into_iter().zip(engine(&refused)) {
        *answer = again;
    }
    done
}

/// Where something in the folder `from` comes in the folder `to`.
pub(crate) fn place_in(path: &Path, from: &Path, to: &Path) -> PathBuf {
    match path.strip_prefix(from) {
        Ok(rest) if rest != Path::new("") => to.join(rest),
        _ => to.to_owned(),
    }
}

/// Only the file, the link or the folder itself, without what is in it.
fn copy_one(from: &Path, to: &Path, data: &Metadata, progress: &Progress) -> Result<(), FileError> {
    progress.is_at(from);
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
        Err(_) => _ = progress.counts.bytes.fetch_sub(copying.counted, Relaxed),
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
// shortcut: an original that only goes with admin rights stays, and the window says so. Hand it to the
// engine when somebody wants to move a program to another drive
pub(crate) fn move_by_copying(
    file: &(PathBuf, PathBuf),
    progress: &Progress,
) -> Result<Arrived, FileError> {
    let (from, _) = file;
    sandbox::check(from)?;
    let copied = copy_files(from_ref(file), progress).pop();
    let Arrived { to, mut left_out } = copied.unwrap_or(Err(FileError::Stopped))?;
    if !left_out.is_empty() {
        return Ok(Arrived { to, left_out });
    }
    let Contents { all, unread, .. } = Contents::of(from, progress)?;
    left_out.extend(unread);
    let check = |path: &Path| check_copy(path, &place_in(path, from, &to));
    for (path, _) in &all {
        if let Err(why) = progress.go_on() {
            left_out.push(LeftOut::new(path, why));
            break;
        }
        left_out.extend(check(path).err().map(|why| LeftOut::new(path, why)));
    }
    if left_out.is_empty() {
        // It was counted when it was copied, and it is too late to stop. Every file is checked once
        // more, because a program can save it while the others go
        delete_all(&all, &Progress::default(), check)?;
    }
    Ok(Arrived { to, left_out })
}

/// Whether the original can go: nobody writes in it, and the copy is the same. A long copy gives
/// other programs the time to change a file, or to put a new one in the folder. Nobody can begin to
/// write in it as long as the answer is open.
fn check_copy(original: &Path, copy: &Path) -> Result<File, FileError> {
    let copy = fs::symlink_metadata(exactly(copy)).map_err(|_| FileError::Changed)?;
    let mut others_may = FILE_SHARE_READ | FILE_SHARE_DELETE;
    if !copy.is_file() {
        others_may |= FILE_SHARE_WRITE; // a folder with something new in it isn't deleted
    }
    let open = |access: FILE_ACCESS_RIGHTS| {
        OpenOptions::new()
            .access_mode(access.0)
            .share_mode(others_may.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(exactly(original))
            .map_err(FileError::from)
    };
    // A program that is running can't be deleted, and Windows only says so to who wants to write
    if let Err(FileError::InUse) = open(FILE_WRITE_DATA) {
        return Err(FileError::InUse);
    }
    let file = open(DELETE | FILE_READ_ATTRIBUTES)?;
    let original = file.metadata()?;
    let apart = original.last_write_time().abs_diff(copy.last_write_time());
    // A USB stick rounds the date, and can be up to two seconds off
    let is_rounded = copy.last_write_time() % 100_000 == 0 && apart <= 20_000_000;
    let is_same_date = !original.is_file() || apart == 0 || is_rounded;
    let is_same_kind = original.file_type() == copy.file_type();
    match is_same_kind && is_same_date && size(&original) == size(&copy) {
        true => Ok(file),
        false => Err(FileError::Changed),
    }
}

/// Gives a file or folder another name in the folder that it is in. Nothing is overwritten, and only
/// changing capitals works. Gives back where it is now.
pub fn rename(from: &Path, to: &Path) -> Result<PathBuf, FileError> {
    sandbox::check(from)?;
    sandbox::check(to)?;
    if from.parent() != to.parent() {
        return Err(FileError::BadName);
    }
    match rename_exactly(from, to) {
        // Windows says this before it says that the name is taken. Then its engine would make up
        // another one
        Err(FileError::Forbidden) if fits(from) => {
            let [old, new] = [from, to].map(|path| path.to_string_lossy().to_lowercase());
            if old != new {
                check_free(to)?;
            }
            engine::rename(from, to)
        }
        done => done.map(|()| to.to_owned()),
    }
}

/// It keeps the permissions that it has, also in another folder on the same drive.
pub(crate) fn rename_exactly(from: &Path, to: &Path) -> Result<(), FileError> {
    check_name(to)?;
    // SAFETY: both paths end with a zero. Without a flag Windows doesn't overwrite anything.
    unsafe { MoveFileExW(&wide(from), &wide(to), MOVE_FILE_FLAGS(0)) }.map_err(FileError::from)
}

/// Gives back where it is now.
pub fn make_folder(path: &Path) -> Result<PathBuf, FileError> {
    make(path, true, fs::create_dir)
}

/// The same for an empty file.
pub fn make_file(path: &Path) -> Result<PathBuf, FileError> {
    make(path, false, |path| File::create_new(path).map(drop))
}

fn make(
    path: &Path,
    is_folder: bool,
    own: impl FnOnce(PathBuf) -> io::Result<()>,
) -> Result<PathBuf, FileError> {
    sandbox::check(path)?;
    check_free(path)?;
    match own(exactly(path)).map_err(FileError::from) {
        Err(FileError::Forbidden) if fits(path) => {
            // As in `can_engine_copy`
            check_free(path)?;
            engine::make(path, is_folder)
        }
        made => made.map(|()| path.to_owned()),
    }
}

/// Gives a file or folder the marks that it had before, such as hidden.
pub fn set_attributes(path: &Path, attributes: u32) -> Result<(), FileError> {
    sandbox::check(path)?;
    // The others say what it is, and nobody can change that
    let marks = FILE_ATTRIBUTE_READONLY
        | FILE_ATTRIBUTE_HIDDEN
        | FILE_ATTRIBUTE_SYSTEM
        | FILE_ATTRIBUTE_ARCHIVE
        | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;
    let marks = FILE_FLAGS_AND_ATTRIBUTES(attributes) & marks;
    // SAFETY: the path ends with a zero.
    unsafe { SetFileAttributesW(&wide(path), marks) }.map_err(FileError::from)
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

/// Deletes files, links, and folders with everything in them, for good. What a link leads to stays.
/// So does a file that is another one by now, and what is new in a folder, and then the folder too.
/// When something in a folder can't be deleted, the rest goes on and the first reason is given back.
pub fn delete_files(mut files: Vec<Contents>, progress: &Progress) -> Vec<Result<(), FileError>> {
    let deleted = files.iter_mut().map(|contents| delete(contents, progress));
    let deleted = deleted.collect();
    or_engine(
        &files,
        deleted,
        |contents| match fits(contents.path()) {
            // The engine would delete what is new as well
            true => contents.check_nothing_new(progress),
            false => Err(FileError::Forbidden),
        },
        |files| engine::delete(files, progress),
    )
}

fn delete(contents: &mut Contents, progress: &Progress) -> Result<(), FileError> {
    sandbox::check(contents.path())?;
    progress.go_on()?;
    contents.check_same()?;
    let deleted = delete_all(&contents.all, progress, |_| Ok(()));
    // A folder that can't be read isn't empty, and this is why
    deleted.map_err(|why| contents.unread.pop().map_or(why, |unread| unread.why))
}

/// The last one goes first, so a folder is empty when its turn comes. Only what is in the list goes,
/// so a file that somebody makes in the meantime stays, and so does its folder. What `check` gives
/// back is kept until the file is gone.
fn delete_all<T>(
    all: &[(PathBuf, Metadata)],
    progress: &Progress,
    check: impl Fn(&Path) -> Result<T, FileError>,
) -> Result<(), FileError> {
    let mut done = Ok(());
    for (path, data) in all.iter().rev() {
        progress.go_on()?;
        progress.is_at(path);
        let deleted = check(path).and_then(|_kept| {
            let deleted = match is_folder(data) {
                true => remove_folder(path, data),
                false => fs::remove_file(exactly(path)),
            };
            deleted.map_err(FileError::from)
        });
        match deleted {
            Ok(()) | Err(FileError::Gone) => progress.add(1, size(data)),
            Err(why) => done = done.and(Err(why)),
        }
    }
    done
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

    // For one file, the way that everybody outside of this file calls them

    fn copy(from: &Path, to: &Path, progress: &Progress) -> Result<Vec<LeftOut>, FileError> {
        let copied = copy_files(&[(from.into(), to.into())], progress).remove(0)?;
        assert_eq!(copied.to, to);
        Ok(copied.left_out)
    }

    fn move_by_copying(
        from: &Path,
        to: &Path,
        progress: &Progress,
    ) -> Result<Vec<LeftOut>, FileError> {
        let moved = super::move_by_copying(&(from.into(), to.into()), progress)?;
        assert_eq!(moved.to, to);
        Ok(moved.left_out)
    }

    fn delete(path: &Path, progress: &Progress) -> Result<(), FileError> {
        delete_files(vec![Contents::of(path, progress)?], progress).remove(0)
    }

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
        attrib(&folder.join("fixed"), &["+r", "+h"]);
        write(
            &folder
                .join("folder.")
                .join("x".repeat(150))
                .join("y".repeat(150)),
            "deep",
        );
        fs::create_dir(folder.join("hidden")).unwrap();
        attrib(&folder.join("hidden"), &["+r", "+h"]);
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
            for made in [rename(&new, taken), make_file(taken), make_folder(taken)] {
                exists(made.map(drop));
            }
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
        // The way to this folder can have short names as well, as on GitHub's machine
        let is_short = |word: &&str| word.contains('~') && !word.contains('\\');
        let short = list.split_whitespace().find(is_short);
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
        attrib(&folder.join("fixed"), &["+r"]);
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

    /// Somebody agrees to lose what they were shown. A question can be open for a long time.
    #[test]
    fn only_what_was_there_when_somebody_looked_is_deleted() {
        let folder = sandbox("looked at");
        let (file, full) = (folder.join("a.txt"), folder.join("full"));
        let taken = folder.join("taken.txt");
        for path in [&file, &taken, &full.join("old.txt")] {
            write(path, "old");
        }
        let none = Progress::default();
        let of = |path: &Path| Contents::of(path, &none).unwrap();
        let seen = vec![of(&file), of(&taken), of(&full)];
        write(&file, "new");
        // Another file with the same size, which was moved here
        write(&folder.join("b.txt"), "two");
        fs::rename(folder.join("b.txt"), &taken).unwrap();
        write(&full.join("new.txt"), "new");
        let deleted = delete_files(seen, &none);
        let is_changed = |done: &Result<(), FileError>| matches!(done, Err(FileError::Changed));
        assert!(deleted.iter().all(is_changed), "{deleted:?}");
        assert_eq!(read(&file) + &read(&taken), "newtwo");
        assert!(tree(&full).into_keys().eq([PathBuf::from("new.txt")]));
    }

    #[test]
    fn new_names_work_with_every_length() {
        let folder = sandbox("names");
        let deep = folder.join("a".repeat(150)).join("b".repeat(150));
        fs::create_dir_all(testing::long(&deep)).unwrap();
        for name in ["plain.txt", "nul", "dot.", "Økonomi"] {
            let (file, sub) = (deep.join(name), deep.join(format!("sub {name}")));
            assert_eq!(make_file(&file).unwrap(), file);
            assert_eq!(make_folder(&sub).unwrap(), sub);
            rename(&file, &sub.with_file_name("RENAMED")).unwrap();
            // Only the capitals
            let renamed = rename(&deep.join("RENAMED"), &deep.join("renamed"));
            assert_eq!(renamed.unwrap(), deep.join("renamed"));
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
            bad(make_file(&deep.join(name)).map(drop));
            bad(make_folder(&deep.join(name)).map(drop));
            bad(rename(&deep.join("a.txt"), &deep.join(name)).map(drop));
            bad(copy(&deep.join("a.txt"), &deep.join(name), &Progress::default()).map(drop));
        }
        bad(rename(&deep.join("a.txt"), &folder.join("a.txt")).map(drop));
        assert_eq!(tree(&deep), before);
        let gone = make_file(&folder.join("gone").join("a.txt"));
        assert!(matches!(gone, Err(FileError::Gone)), "{gone:?}");
    }

    #[test]
    fn a_folder_can_get_its_marks_back() {
        let folder = sandbox("marks");
        let attributes = || fs::metadata(&*folder).unwrap().file_attributes();
        attrib(&folder, &["+r", "+h", "+s"]);
        let marked = attributes();
        attrib(&folder, &["-r", "-h", "-s"]);
        assert_ne!(attributes(), marked);
        super::set_attributes(&folder, marked).unwrap();
        assert_eq!(attributes(), marked);
        attrib(&folder, &["-r", "-h", "-s"]);
    }

    #[test]
    fn only_an_empty_folder_is_removed() {
        let folder = sandbox("empty");
        let (empty, full) = (folder.join("empty"), folder.join("full"));
        fs::create_dir(&empty).unwrap();
        attrib(&empty, &["+r"]);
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

    /// Every original is checked first, and the one that was checked first is deleted last.
    #[test]
    fn what_is_saved_while_the_originals_go_is_not_lost() {
        let folder = sandbox("late save");
        let (from, to) = (folder.join("from"), folder.join("to"));
        let names: Vec<_> = (0..3000).map(|n| format!("{n:04}.txt")).collect();
        for name in &names {
            write(&from.join(name), "old");
        }
        let (first, last) = (from.join(&names[0]), from.join(&names[2999]));
        let (moved, saved) = thread::scope(|scope| {
            let saving = scope.spawn(|| {
                while is_there(&last) {
                    thread::yield_now();
                }
                // A program saves a file that is still there
                let mut options = OpenOptions::new();
                let file = options.write(true).truncate(true).open(long(&first));
                file.and_then(|mut file| io::Write::write_all(&mut file, b"new work"))
            });
            let moved = move_by_copying(&from, &to, &Progress::default());
            (moved, saving.join().unwrap())
        });
        saved.expect("the file was gone before it could be saved, so this run says nothing");
        let places = [&first, &to.join(&names[0])];
        let texts: Vec<_> = places
            .iter()
            .filter(|place| is_there(place))
            .map(|place| read(place))
            .collect();
        assert!(
            texts.iter().any(|text| text == "new work"),
            "{texts:?} is left of it, and the move says {moved:?}"
        );
    }

    /// Such as the log of a server. Node, Go and Rust let others delete a file that they write in.
    #[test]
    fn a_file_that_a_program_still_writes_in_is_not_taken_away() {
        let folder = sandbox("open log");
        let (from, to) = (folder.join("log.txt"), folder.join("to.txt"));
        let mut log = fs::File::create(&from).unwrap();
        io::Write::write_all(&mut log, b"one ").unwrap();
        let moved = move_by_copying(&from, &to, &Progress::default());
        io::Write::write_all(&mut log, b"two").unwrap();
        drop(log);
        let places = [&from, &to].into_iter().filter(|place| is_there(place));
        let texts: Vec<_> = places.map(|place| read(place)).collect();
        assert!(
            texts.iter().any(|text| text == "one two"),
            "{texts:?} is left of it, and the move says {moved:?}"
        );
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
            make_file(&from.join("dead")).map(drop),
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

    /// Windows says that a file may not be renamed before it says that the name is taken. Then its
    /// engine is asked, and that would make up another name.
    #[test]
    fn a_name_that_is_taken_is_found_before_the_engine_is_asked() {
        let folder = sandbox("denied");
        let above = folder.join("above");
        let (from, to) = (above.join("a.txt"), above.join("b.txt"));
        write(&from, "a");
        write(&to, "b");
        let (path, file) = (above.display().to_string(), from.display().to_string());
        run("icacls", &[&path, "/deny", "*S-1-1-0:(DC)"]);
        run("icacls", &[&file, "/deny", "*S-1-1-0:(DE)"]);
        let renamed = rename(&from, &to);
        run("icacls", &[&path, "/remove:d", "*S-1-1-0"]);
        run("icacls", &[&file, "/remove:d", "*S-1-1-0"]);
        assert!(matches!(renamed, Err(FileError::Exists)), "{renamed:?}");
    }
}
