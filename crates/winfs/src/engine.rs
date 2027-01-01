//! Windows' own engine for files, the one that Explorer uses. It gives files the permissions of the
//! folder that they come to, and it is the only way to the Recycle Bin and back. Its traps are in
//! section 12 of `INSTRUCTIONS.md`.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicIsize, Ordering::Relaxed},
    },
};

use windows::{
    Win32::{
        Foundation::{E_ABORT, HWND},
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::{
            FILEOPERATION_FLAGS, FOF_NO_CONNECTED_ELEMENTS, FOF_NO_UI, FOF_RENAMEONCOLLISION,
            FOF_WANTNUKEWARNING, FOFX_PRESERVEFILEEXTENSIONS, FOFX_RECYCLEONDELETE, FileOperation,
            IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
            IShellItem, SHCreateItemFromParsingName, SHCreateItemFromRelativeName,
            TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{HRESULT, HSTRING, PCWSTR, Ref, Result as Answer, implement},
};

use crate::{
    admin::Engines,
    error::FileError,
    files::{
        Arrived, LeftOut, Progress, check_free, check_into_itself, move_by_copying, rename_exactly,
    },
    folder::{exactly, plain},
    look::{Contents, Fitting, fits, is_same_drive, measure},
    sandbox,
    shell::{on_shared_thread, on_shell_thread, path_of},
};

static OWNER: AtomicIsize = AtomicIsize::new(0);

/// Sets the window that Windows' own questions belong to.
pub fn set_owner(window: isize) {
    OWNER.store(window, Relaxed);
}

pub(crate) fn owner() -> HWND {
    HWND(OWNER.load(Relaxed) as _)
}

/// A file that is in the Recycle Bin, under a name that Windows has made up. Only `recycle` makes
/// these.
#[derive(Clone, Debug)]
pub struct Binned(PathBuf);

impl Binned {
    pub fn place(&self) -> &Path {
        &self.0
    }
}

/// Puts files in the Recycle Bin. What Windows would delete for good is refused.
pub fn recycle(files: Fitting, progress: &Progress) -> Vec<(PathBuf, Result<Binned, FileError>)> {
    let Fitting(files) = files;
    let said = each(&files, true, progress, |operation, (path, _), sink| {
        sandbox::check(path)?;
        operation.delete(path, sink)
    });
    let binned = said.into_iter().map(|said| said.place().map(Binned));
    files
        .into_iter()
        .map(|(path, _)| path)
        .zip(binned)
        .collect()
}

/// Takes files out of the Recycle Bin. Each of them gets a full new path, and nothing may be there.
pub fn restore(files: Vec<(Binned, PathBuf)>, progress: &Progress) -> Vec<Result<(), FileError>> {
    let said = each(
        &files,
        false,
        progress,
        |operation, (Binned(place), to), sink| {
            sandbox::check(to)?;
            check_free(to)?;
            operation.move_to(place, to, sink)
        },
    );
    said.into_iter()
        .map(|said| said.place().map(drop))
        .collect()
}

enum Way {
    Engine,
    Rename,
    Copy,
}

/// Moves files, folders and links. Each of them gets a full new path, and nothing may be there.
///
/// After an error the original is whole, with one exception. When it turns out that a part of it
/// can't be deleted after it was copied to another drive, the whole copy is at the new place.
pub fn move_files(
    files: &[(PathBuf, PathBuf)],
    progress: &Progress,
) -> Vec<Result<Arrived, FileError>> {
    let ways: Vec<_> = files.iter().map(|(from, to)| way(from, to)).collect();
    let for_engine = files.iter().zip(&ways);
    let for_engine = for_engine.filter(|(_, way)| matches!(way, Ok(Way::Engine)));
    let for_engine: Vec<_> = for_engine.map(|(file, _)| file).collect();
    let said = each(
        &for_engine,
        false,
        progress,
        |operation, (from, to), sink| operation.move_to(from, to, sink),
    );
    let mut said = said.into_iter();
    let moved = files.iter().zip(ways).map(|(file, way)| {
        let (from, to) = file;
        let to = match way? {
            Way::Engine => said.next().unwrap_or_default().named(to)?,
            Way::Rename => {
                progress.go_on()?;
                rename_exactly(from, to)?;
                add_size(to, progress);
                to.clone()
            }
            Way::Copy => return move_by_copying(file, progress),
        };
        let left_out = Vec::new();
        Ok(Arrived { to, left_out })
    });
    moved.collect()
}

fn way(from: &Path, to: &Path) -> Result<Way, FileError> {
    sandbox::check(from)?;
    sandbox::check(to)?;
    check_free(to)?;
    check_into_itself(from, &fs::symlink_metadata(exactly(from))?, to)?;
    let (Some(out_of), Some(into)) = (from.parent(), to.parent()) else {
        return Err(FileError::BadName);
    };
    Ok(if !is_same_drive(out_of, into) {
        Way::Copy
    } else if fits(from) && fits(to) {
        Way::Engine
    } else {
        // shortcut: these keep the permissions of their old folder, until Windows' engine can work
        // with such names
        Way::Rename
    })
}

// What our own code was refused. Windows' engine finds the real reason, and does what needs admin
// rights. Whoever calls these has asked the sandbox.

/// Gives back where it is now, and so does `make`.
pub(crate) fn rename(from: &Path, to: &Path) -> Result<PathBuf, FileError> {
    let said = one(&Progress::default(), |operation, sink| {
        let (item, (_, name)) = (operation.item(from)?, operation.parts(to)?);
        // SAFETY: as in `Operation::move_to`.
        unsafe { operation.engine.RenameItem(&item, &name, sink) }.map_err(FileError::from)
    });
    said.named(to)
}

pub(crate) fn make(path: &Path, is_folder: bool) -> Result<PathBuf, FileError> {
    let kind = if is_folder {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    let said = one(&Progress::default(), |operation, sink| {
        let (folder, name) = operation.parts(path)?;
        let engine = &operation.engine;
        // SAFETY: as in `Operation::move_to`.
        unsafe { engine.NewItem(&folder, kind.0, &name, PCWSTR::null(), sink) }
            .map_err(FileError::from)
    });
    said.named(path)
}

/// For good.
pub(crate) fn delete(files: &[&Contents], progress: &Progress) -> Vec<Result<(), FileError>> {
    let said = each(files, false, progress, |operation, contents, sink| {
        sandbox::check(contents.path())?;
        operation.delete(contents.path(), sink)
    });
    let deleted = said
        .into_iter()
        .map(|said| match said.failed.into_iter().next() {
            Some(failed) => Err(failed.why),
            None => Ok(()),
        });
    deleted.collect()
}

pub(crate) fn copy(
    files: &[&(PathBuf, PathBuf)],
    progress: &Progress,
) -> Vec<Result<Arrived, FileError>> {
    let said = each(files, false, progress, |operation, (from, to), sink| {
        sandbox::check(to)?;
        let (item, (folder, name)) = (operation.item(from)?, operation.parts(to)?);
        // SAFETY: as in `Operation::move_to`.
        unsafe { operation.engine.CopyItem(&item, &folder, &name, sink) }.map_err(FileError::from)
    });
    let copied = said.into_iter().zip(files).map(|(mut said, (_, to))| {
        // What is missing in a folder doesn't keep the folder from being there
        let left_out = match said.place {
            Some(_) => std::mem::take(&mut said.failed),
            None => Vec::new(),
        };
        let to = said.named(to)?;
        Ok(Arrived { to, left_out })
    });
    copied.collect()
}

/// What Windows has said about one file.
#[derive(Debug, Default)]
struct Said {
    is_over: bool,
    /// Where it is now.
    place: Option<PathBuf>,
    /// The file itself, or something in it when it is a folder.
    failed: Vec<LeftOut>,
}

impl Said {
    fn fail(&mut self, path: PathBuf, why: FileError) {
        self.is_over = true;
        self.failed.push(LeftOut { path, why });
    }

    /// This user may not do it, and nothing of it is at a new place.
    fn is_refused(&self) -> bool {
        let first = self.failed.first();
        self.place.is_none() && first.is_some_and(|first| matches!(first.why, FileError::Forbidden))
    }

    /// Only a file with a new place counts as done. One that was deleted for good has none.
    fn place(self) -> Result<PathBuf, FileError> {
        match (self.failed.into_iter().next(), self.place) {
            (Some(failed), _) => Err(failed.why),
            (None, Some(place)) => Ok(place),
            (None, None) => Err(other("Windows didn't say where the file is now")),
        }
    }

    /// The same in the words of whoever asked: this path, with the name that the file has got.
    fn named(self, to: &Path) -> Result<PathBuf, FileError> {
        let place = self.place()?;
        Ok(to.with_file_name(place.file_name().unwrap_or_default()))
    }
}

fn other(reason: &str) -> FileError {
    FileError::Windows(io::Error::other(reason))
}

/// The engine's thread writes in it, through the sink of that file.
type Shared = Arc<Mutex<Said>>;

fn open(said: &Shared) -> MutexGuard<'_, Said> {
    said.lock().unwrap_or_else(PoisonError::into_inner)
}

fn one(
    progress: &Progress,
    add: impl Fn(&Operation, &IFileOperationProgressSink) -> Result<(), FileError> + Sync,
) -> Said {
    let add = |operation: &_, (): &(), sink: &_| add(operation, sink);
    let said = each(&[()], false, progress, add).into_iter().next();
    said.unwrap_or_default()
}

/// Does the same with every file, and `add` says what. What is refused is tried once more with admin
/// rights, if somebody gives them.
fn each<T: Sync>(
    files: &[T],
    to_bin: bool,
    progress: &Progress,
    add: impl Fn(&Operation, &T, &IFileOperationProgressSink) -> Result<(), FileError> + Sync,
) -> Vec<Said> {
    let mut all = each_with(None, &Vec::from_iter(files), to_bin, progress, &add);
    let (mut refused, mut answers) = (Vec::new(), Vec::new());
    for (file, said) in files.iter().zip(&mut all) {
        if said.is_refused() {
            refused.push(file);
            answers.push(said);
        }
    }
    if refused.is_empty() || progress.is_stopped() {
        return all;
    }
    if let Some(engines) = progress.admin().engines() {
        let again = each_with(Some(engines), &refused, to_bin, progress, &add);
        for (answer, again) in answers.into_iter().zip(again) {
            *answer = again;
        }
    }
    all
}

/// That takes as few operations as possible, because each of them needs some milliseconds for itself.
fn each_with<T: Sync>(
    engines: Option<&Engines>,
    files: &[&T],
    to_bin: bool,
    progress: &Progress,
    add: &(impl Fn(&Operation, &T, &IFileOperationProgressSink) -> Result<(), FileError> + Sync),
) -> Vec<Said> {
    if files.is_empty() {
        return Vec::new(); // or Windows would still need some milliseconds
    }
    let all: Vec<_> = files.iter().map(|_| Shared::default()).collect();
    let work = || {
        while !progress.is_stopped() {
            // An operation ends at the first file that is refused, and then the next one takes the
            // rest. Getting files ready takes time too, so that is never all of them
            let rest = files
                .iter()
                .zip(&all)
                .filter(|(_, said)| !open(said).is_over);
            let rest: Vec<_> = rest.take(500).collect();
            let Some((_, first)) = rest.first() else {
                break;
            };
            let operation = Operation::new(engines, to_bin, progress)?;
            for (file, said) in &rest {
                let sink = Sink::start(to_bin, progress, Some(said));
                if let Err(why) = add(&operation, file, &sink) {
                    open(said).fail(PathBuf::new(), why);
                }
            }
            // SAFETY: the engine is the one of this thread.
            let ended = unsafe { operation.engine.PerformOperations() };
            // Something must come out of it, or this would go on forever
            if !open(first).is_over && !progress.is_stopped() {
                let why = ended.err().map(FileError::from);
                let why = why.unwrap_or_else(|| other("Windows did nothing with it"));
                open(first).fail(PathBuf::new(), why);
            }
        }
        Ok(())
    };
    let done = match engines {
        Some(_) => on_shared_thread(work),
        None => on_shell_thread(work),
    };
    let all = all.iter().map(|said| {
        let mut said = std::mem::take(&mut *open(said));
        if !said.is_over {
            let why = done.as_ref().err().map(|error| other(&error.to_string()));
            said.fail(PathBuf::new(), why.unwrap_or(FileError::Stopped));
        }
        said
    });
    all.collect()
}

struct Operation {
    engine: IFileOperation,
    /// Windows needs some milliseconds to find its way to a folder, and hardly any for a file in it.
    folders: RefCell<HashMap<PathBuf, IShellItem>>,
}

/// Our own checks come first. Most of these are there for when something changes after that. The
/// engine never asks for admin rights itself, see `admin.rs`.
fn flags(to_bin: bool) -> FILEOPERATION_FLAGS {
    let mut flags = FOF_NO_UI
        | FOF_RENAMEONCOLLISION
        | FOFX_PRESERVEFILEEXTENSIONS
        // Or the folder `page_files` goes with the file `page.htm`, and nobody hears about it
        | FOF_NO_CONNECTED_ELEMENTS;
    if to_bin {
        flags |= FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING;
    }
    flags
}

impl Operation {
    fn new(engines: Option<&Engines>, to_bin: bool, progress: &Progress) -> Answer<Self> {
        // This one is only there to stop in the middle of a file
        let sink = Sink::start(false, progress, None);
        // SAFETY: the engine is new, and only this thread has it.
        let engine = unsafe {
            let engine: IFileOperation = match engines {
                Some(engines) => engines.engine()?,
                None => CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?,
            };
            engine.SetOperationFlags(flags(to_bin))?;
            engine.SetOwnerWindow(owner())?;
            engine.Advise(&sink)?;
            engine
        };
        let folders = RefCell::default();
        Ok(Self { engine, folders })
    }

    fn delete(&self, path: &Path, sink: &IFileOperationProgressSink) -> Result<(), FileError> {
        let item = self.item(path)?;
        // SAFETY: the item is alive, and Windows holds on to it and to the sink.
        unsafe { self.engine.DeleteItem(&item, sink) }.map_err(FileError::from)
    }

    fn move_to(
        &self,
        from: &Path,
        to: &Path,
        sink: &IFileOperationProgressSink,
    ) -> Result<(), FileError> {
        let (item, (folder, name)) = (self.item(from)?, self.parts(to)?);
        // SAFETY: the items are alive, and the name ends with a zero. Windows holds on to them all.
        unsafe { self.engine.MoveItem(&item, &folder, &name, sink) }.map_err(FileError::from)
    }

    fn item(&self, path: &Path) -> Result<IShellItem, FileError> {
        let (folder, name) = self.parts(path)?;
        // SAFETY: the folder is alive, and the name ends with a zero.
        unsafe { SHCreateItemFromRelativeName(&folder, &name, None) }.map_err(FileError::from)
    }

    /// The folder of a path, and the name in it. Windows' engine would work on another file when it
    /// can't use the path as it is.
    fn parts(&self, path: &Path) -> Result<(IShellItem, HSTRING), FileError> {
        let (Some(folder), Some(name), true) = (path.parent(), path.file_name(), fits(path)) else {
            return Err(FileError::BadName);
        };
        if let Some(known) = self.folders.borrow().get(folder) {
            return Ok((known.clone(), name.into()));
        }
        // Through a link it can be on another drive than it looks. Windows' engine must know that,
        // or it copies what it should only rename, and then a link becomes an empty folder
        let real = fs::canonicalize(exactly(folder)).map(plain).ok();
        let real = real.filter(|real| fits(real));
        let real = HSTRING::from(real.as_deref().unwrap_or(folder));
        // SAFETY: the path ends with a zero.
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(&real, None)? };
        self.folders
            .borrow_mut()
            .insert(folder.into(), item.clone());
        Ok((item, name.into()))
    }
}

/// Hears what Windows does with one file, and can stop it. Every file has its own, so what happens
/// to one of them can't be taken for another. An engine in another process calls these on any thread.
#[implement(IFileOperationProgressSink)]
struct Sink {
    to_bin: bool,
    progress: Progress,
    /// The sink of the whole operation has none, because it hears everything once more.
    said: Option<Shared>,
}

impl Sink {
    fn start(
        to_bin: bool,
        progress: &Progress,
        said: Option<&Shared>,
    ) -> IFileOperationProgressSink {
        let (progress, said) = (progress.clone(), said.cloned());
        Self {
            to_bin,
            progress,
            said,
        }
        .into()
    }
}

impl Sink_Impl {
    /// Every file that Windows is going to work on comes here, also those in a folder. `name` is the
    /// one that it gets. What comes out of the Recycle Bin has a name there that nobody knows.
    fn before(&self, item: Ref<IShellItem>, name: Option<&PCWSTR>) -> Answer<()> {
        // SAFETY: Windows gives a text that ends with a zero, or nothing.
        let name = name.filter(|name| !name.is_null() && !unsafe { name.is_empty() });
        // SAFETY: as above.
        let name = name.and_then(|name| unsafe { name.to_string() }.ok());
        let path = name.map(PathBuf::from);
        if let Some(path) = path.or_else(|| path_of(item.as_ref()?)) {
            self.progress.is_at(&path);
        }
        self.go_on()
    }

    fn go_on(&self) -> Answer<()> {
        Ok(self.progress.go_on().map_err(|_| E_ABORT)?)
    }

    fn after(&self, item: Ref<IShellItem>, done: HRESULT, new: Ref<IShellItem>) -> Answer<()> {
        let Some(said) = &self.said else {
            return Ok(());
        };
        let mut said = open(said);
        said.is_over = true;
        if let Err(error) = done.ok() {
            let path = item.as_ref().and_then(path_of);
            said.fail(path.unwrap_or_default(), error.into());
        } else if let Some(place) = new.as_ref().and_then(path_of) {
            add_size(&place, &self.progress);
            // A folder comes before what is in it
            said.place.get_or_insert(place);
        }
        Ok(())
    }
}

/// Counts something that has just come to its new place.
fn add_size(place: &Path, progress: &Progress) {
    let size = measure(place, progress);
    progress.add(size.files, size.bytes);
}

type Item<'a> = Ref<'a, IShellItem>;

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn PreDeleteItem(&self, flags: u32, item: Item) -> Answer<()> {
        self.before(item, None)?;
        if self.to_bin && flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            if let Some(said) = &self.said {
                let why = other("Windows would delete it for good");
                open(said).fail(PathBuf::new(), why);
            }
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn PostDeleteItem(&self, _: u32, item: Item, done: HRESULT, new: Item) -> Answer<()> {
        self.after(item, done, new)
    }

    fn PreMoveItem(&self, _: u32, item: Item, _: Item, name: &PCWSTR) -> Answer<()> {
        self.before(item, Some(name))
    }

    #[rustfmt::skip]
    fn PostMoveItem(&self, _: u32, item: Item, _: Item, _: &PCWSTR, done: HRESULT, new: Item) -> Answer<()> {
        self.after(item, done, new)
    }

    fn PreCopyItem(&self, _: u32, item: Item, _: Item, name: &PCWSTR) -> Answer<()> {
        self.before(item, Some(name))
    }

    #[rustfmt::skip]
    fn PostCopyItem(&self, _: u32, item: Item, _: Item, _: &PCWSTR, done: HRESULT, new: Item) -> Answer<()> {
        self.after(item, done, new)
    }

    fn PreRenameItem(&self, _: u32, item: Item, name: &PCWSTR) -> Answer<()> {
        self.before(item, Some(name))
    }

    #[rustfmt::skip]
    fn PostRenameItem(&self, _: u32, item: Item, _: &PCWSTR, done: HRESULT, new: Item) -> Answer<()> {
        self.after(item, done, new)
    }

    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Answer<()> {
        self.go_on()
    }

    #[rustfmt::skip]
    fn PostNewItem(&self, _: u32, folder: Item, _: &PCWSTR, _: &PCWSTR, _: u32, done: HRESULT, new: Item) -> Answer<()> {
        self.after(folder, done, new)
    }

    fn UpdateProgress(&self, _: u32, _: u32) -> Answer<()> {
        self.go_on()
    }

    fn StartOperations(&self) -> Answer<()> {
        Ok(())
    }

    fn FinishOperations(&self, _: HRESULT) -> Answer<()> {
        Ok(())
    }

    fn ResetTimer(&self) -> Answer<()> {
        Ok(())
    }

    fn PauseTimer(&self) -> Answer<()> {
        Ok(())
    }

    fn ResumeTimer(&self) -> Answer<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use windows::{
        Win32::{System::Com::IClientSecurity, UI::Shell::FOFX_SHOWELEVATIONPROMPT},
        core::Interface,
    };

    use super::*;
    use crate::{
        admin::Admin,
        check_for_bin, sandbox,
        testing::{self, *},
    };

    fn name_of(path: &Path) -> &str {
        path.file_name().unwrap().to_str().unwrap()
    }

    // For one file

    fn copy(from: &Path, to: &Path, progress: &Progress) -> Result<Arrived, FileError> {
        super::copy(&[&(from.into(), to.into())], progress).remove(0)
    }

    fn delete(path: &Path, progress: &Progress) -> Result<(), FileError> {
        super::delete(&[&Contents::of(path, progress)?], progress).remove(0)
    }

    /// Everything that can go to the bin, without the files that Windows would delete for good.
    fn recycled(
        files: &[PathBuf],
        progress: &Progress,
        bin: &mut CleanBin,
    ) -> Vec<(PathBuf, Result<Binned, FileError>)> {
        let checked = check_for_bin(files.to_vec(), &Progress::default());
        assert!(checked.others.is_empty(), "{:?}", checked.others);
        let done = recycle(checked.fitting, progress);
        let places = done.iter().filter_map(|(_, done)| done.as_ref().ok());
        bin.0.extend(places.map(|binned| binned.place().to_owned()));
        done
    }

    #[test]
    fn what_was_deleted_comes_back_as_it_was() {
        let folder = sandbox("bin");
        let mut bin = CleanBin::default();
        let (shared, outside) = (folder.join("shared"), folder.join("outside"));
        write(&outside.join("keep.txt"), "keep");
        fs::create_dir(&shared).unwrap();
        share(&shared);
        write(&shared.join("Økonomi.txt"), "a");
        write(&shared.join("fixed.txt"), "fixed");
        attrib(&shared.join("fixed.txt"), &["+r", "+h"]);
        write(&shared.join("web.txt"), "web");
        write(&shared.join("web.txt:Zone.Identifier"), "ZoneId=3");
        write(&shared.join("mappe").join("sub").join("b.txt"), "b");
        junction(&shared.join("mappe").join("link"), &outside);
        junction(&shared.join("link"), &outside);
        junction(&shared.join("dead link"), &folder.join("not there"));
        let (before, beside) = (tree(&shared), tree(&outside));

        let names = [
            "Økonomi.txt",
            "fixed.txt",
            "web.txt",
            "mappe",
            "link",
            "dead link",
        ];
        let files = names.map(|name| shared.join(name));
        let progress = Progress::default();
        let done = recycled(&files, &progress, &mut bin);
        assert_eq!(progress.done(), (9, 10));
        assert!(tree(&shared).is_empty());
        assert_eq!(tree(&outside), beside);

        let back = done
            .into_iter()
            .map(|(path, binned)| (binned.unwrap(), path));
        let progress = Progress::default();
        let back = restore(back.collect(), &progress);
        assert!(back.iter().all(Result::is_ok), "{back:?}");
        assert_eq!(progress.done(), (9, 10));
        // The last one, and not by the name that it had in the bin
        assert_eq!(name_of(&progress.place()), "dead link");
        assert_eq!(tree(&shared), before);
        assert_eq!(read(&shared.join("web.txt:Zone.Identifier")), "ZoneId=3");
        assert_eq!(tree(&outside), beside);
        // Its own permissions would be those of the Recycle Bin, where nobody else may read it
        assert!(names[..4].iter().all(|name| is_shared(&shared.join(name))));
        assert!(!is_shared(&outside) && !is_shared(&outside.join("keep.txt")));
    }

    /// On the way to it Windows could take it for a file on another drive.
    #[test]
    fn windows_hears_where_a_file_behind_a_link_really_is() {
        let folder = sandbox("bin link");
        let mut bin = CleanBin::default();
        write(&folder.join("real").join("a.txt"), "a");
        junction(&folder.join("link"), &folder.join("real"));
        let file = folder.join("link").join("a.txt");
        let done = recycled(from_ref(&file), &Progress::default(), &mut bin);
        let binned = done.into_iter().next().unwrap().1.unwrap();
        // Windows writes down where the file came from, as two bytes per letter
        let name = binned.place().file_name().unwrap().to_str().unwrap();
        let note = binned.place().with_file_name(name.replacen("$R", "$I", 1));
        let note = fs::read(note)
            .unwrap()
            .into_iter()
            .filter(|byte| *byte != 0);
        let note = String::from_utf8_lossy(&note.collect::<Vec<_>>()).into_owned();
        assert!(note.contains(r"\real\a.txt"), "{note}");
        let back = restore(vec![(binned, file)], &Progress::default());
        assert!(back[0].is_ok() && is_there(&folder.join("real").join("a.txt")));
    }

    /// The way to the bin is longer than the way to this folder, so in there it gets too long.
    #[test]
    fn the_longest_paths_that_fit_come_back_too() {
        let folder = sandbox("bin long");
        let mut bin = CleanBin::default();
        let top = folder.join("t");
        let used = top.as_os_str().len() + 102;
        let inner = top.join("x".repeat(100)).join("y".repeat(259 - used));
        let alone = folder.join("z".repeat(259 - folder.as_os_str().len() - 1));
        for file in [&inner, &alone] {
            assert_eq!(file.as_os_str().len(), 259);
            write(file, "deep");
        }
        let before = tree(&folder);
        let files = [top, alone];
        let done = recycled(&files, &Progress::default(), &mut bin);
        assert!(tree(&folder).is_empty());
        let back = done
            .into_iter()
            .map(|(path, binned)| (binned.unwrap(), path));
        let back = restore(back.collect(), &Progress::default());
        assert!(back.iter().all(Result::is_ok), "{back:?}");
        assert_eq!(tree(&folder), before);
    }

    #[test]
    fn moved_files_get_the_permissions_of_the_folder_that_they_come_to() {
        let folder = sandbox("move");
        let (private, shared) = (folder.join("private"), folder.join("shared"));
        let (outside, long) = (folder.join("outside"), shared.join("l".repeat(200)));
        fs::create_dir_all(testing::long(&long)).unwrap();
        share(&shared);
        write(&outside.join("keep.txt"), "keep");
        write(&private.join("a.txt"), "a");
        let odd = private.join("odd");
        for name in ["nul", "dot.", "space ", "aux.txt"] {
            write(&odd.join(name), name);
        }
        write(&odd.join("x".repeat(120)).join("y".repeat(120)), "deep");
        junction(&odd.join("link"), &outside);
        junction(&private.join("link"), &outside);
        write(&private.join("dot."), "dot");
        write(&private.join("b.txt"), "b");
        let (odd_before, beside) = (tree(&odd), tree(&outside));

        let names = ["a.txt", "odd", "link", "dot."];
        let mut files: Vec<_> = names
            .map(|name| (private.join(name), shared.join(name)))
            .into();
        files.push((private.join("b.txt"), long.join("b.txt")));
        let progress = Progress::default();
        for (moved, (_, to)) in move_files(&files, &progress).into_iter().zip(&files) {
            let moved = moved.unwrap();
            assert!(moved.to == *to && moved.left_out.is_empty());
        }
        assert!(tree(&private).is_empty());
        assert_eq!(progress.done(), (12, 1 + 20 + 4 + 3 + 1));
        assert_eq!(tree(&shared.join("odd")), odd_before);
        assert_eq!(
            read(&shared.join("dot.")) + &read(&long.join("b.txt")),
            "dotb"
        );
        assert!(is_shared(&shared.join("a.txt")) && is_shared(&shared.join("odd")));
        assert!(is_shared(&shared.join("odd").join("aux.txt")));
        // What a link leads to doesn't come along
        assert_eq!(tree(&outside), beside);
        assert!(!is_shared(&outside) && !is_shared(&outside.join("keep.txt")));
    }

    #[test]
    fn what_cannot_be_moved_stays_and_the_others_go_on() {
        let folder = sandbox("move some");
        let to = folder.join("to");
        for name in ["open.txt", "first.txt", "taken.txt", "last.txt"] {
            write(&folder.join(name), name);
        }
        write(&folder.join("busy").join("sub").join("open.txt"), "open");
        write(&to.join("taken.txt"), "older");
        junction(&folder.join("way to itself"), &to);
        let held = [
            hold(&folder.join("open.txt")),
            hold(&folder.join("busy").join("sub").join("open.txt")),
        ];
        let before = tree(&folder);

        let names = [
            "first.txt",
            "open.txt",
            "missing.txt",
            "busy",
            "taken.txt",
            "last.txt",
        ];
        let mut files: Vec<_> = names.map(|name| (folder.join(name), to.join(name))).into();
        files.push((to.clone(), to.join("sub")));
        files.push((to.clone(), folder.join("way to itself").join("sub")));
        files.push((folder.join("last.txt"), to.join("last:b")));
        let moved = move_files(&files, &Progress::default());
        let moved = moved.into_iter().map(|moved| moved.map(|moved| moved.to));
        let moved: Vec<_> = moved.collect();
        assert!(matches!(&moved[0], Ok(path) if *path == to.join("first.txt")));
        assert!(matches!(&moved[1], Err(FileError::InUse)), "{moved:?}");
        assert!(matches!(&moved[2], Err(FileError::Gone)), "{moved:?}");
        assert!(matches!(&moved[3], Err(FileError::InUse)), "{moved:?}");
        assert!(matches!(&moved[4], Err(FileError::Exists)), "{moved:?}");
        assert!(matches!(&moved[5], Ok(path) if *path == to.join("last.txt")));
        assert!(matches!(&moved[6], Err(FileError::IntoItself)), "{moved:?}");
        assert!(matches!(&moved[7], Err(FileError::IntoItself)), "{moved:?}");
        assert!(matches!(&moved[8], Err(FileError::BadName)), "{moved:?}");
        drop(held);
        fs::rename(to.join("first.txt"), folder.join("first.txt")).unwrap();
        fs::rename(to.join("last.txt"), folder.join("last.txt")).unwrap();
        assert_eq!(tree(&folder), before);
    }

    /// The same for the Recycle Bin: whoever hears that it failed still has all of it.
    #[test]
    fn a_folder_with_an_open_file_stays_whole() {
        let folder = sandbox("bin busy r-spec");
        let mut bin = CleanBin::default();
        let busy = folder.join("busy");
        for name in ["a.txt", "open.txt", "z.txt"] {
            write(&busy.join("sub").join(name), name);
        }
        write(&busy.join("first.txt"), "first");
        let before = tree(&folder);
        let held = hold(&busy.join("sub").join("open.txt"));
        let done = recycled(from_ref(&busy), &Progress::default(), &mut bin);
        assert!(matches!(done[0].1, Err(FileError::InUse)), "{done:?}");
        drop(held);
        assert_eq!(tree(&folder), before);
    }

    /// Without our own check, as when another program takes the name right after it.
    #[test]
    fn a_name_that_is_taken_at_the_last_moment_is_not_overwritten() {
        let folder = sandbox("taken");
        write(&folder.join("a.txt"), "new");
        write(&folder.join("to").join("a.txt"), "old");
        let (from, to) = (folder.join("a.txt"), folder.join("to").join("a.txt"));
        let none = Progress::default();
        let said = one(&none, |operation, sink| operation.move_to(&from, &to, sink));
        let place = said.place().unwrap();
        assert!(place.file_name() != to.file_name() && place.extension() == to.extension());
        assert_eq!(read(&to) + &read(&place), "oldnew");

        // And whoever asks hears where it is, or Ctrl+Z would take the file that was there
        for made in [
            copy(&place, &to, &none).map(|copied| copied.to),
            rename(&place, &to),
            make(&to, true),
            make(&to, false),
        ] {
            let made = made.unwrap();
            assert!(made != to && is_there(&made), "{made:?}");
        }
        assert_eq!(read(&to), "old");
        assert_eq!(tree(&folder.join("to")).len(), 5);
    }

    #[test]
    fn a_stop_leaves_the_rest_where_it_is() {
        let folder = sandbox("bin stop");
        let mut bin = CleanBin::default();
        let files: Vec<_> = (0..60).map(|n| folder.join(format!("{n}.txt"))).collect();
        files.iter().for_each(|file| write(file, "a"));
        let progress = Progress::default();
        let done = std::thread::scope(|scope| {
            scope.spawn(|| {
                while progress.done().0 < 3 {
                    std::thread::yield_now();
                }
                progress.stop();
            });
            recycled(&files, &progress, &mut bin)
        });
        let gone = done.iter().filter(|(_, done)| done.is_ok()).count();
        assert!((3..60).contains(&gone), "{gone}");
        assert!(name_of(&progress.place()).ends_with(".txt"));
        for (path, done) in &done {
            assert_eq!(is_there(path), done.is_err());
            assert!(matches!(done, Ok(_) | Err(FileError::Stopped)), "{done:?}");
        }
        let back = done
            .into_iter()
            .filter_map(|(path, done)| Some((done.ok()?, path)));
        let back = restore(back.collect(), &Progress::default());
        assert!(back.iter().all(Result::is_ok));
        assert!(files.iter().all(|file| is_there(file)));
    }

    /// The flags that keep files out of harm are taken away for as long as `bad.txt` is there.
    #[test]
    fn what_windows_would_delete_for_good_is_refused() {
        let folder = sandbox("refused");
        let files = ["bad.txt", "good.txt"].map(|name| folder.join(name));
        files.iter().for_each(|file| write(file, "a"));
        let progress = Progress::default();
        let said = each(&files, true, &progress, |operation, path, sink| {
            if path.ends_with("bad.txt") {
                // SAFETY: the engine belongs to this thread.
                unsafe { operation.engine.SetOperationFlags(FOF_NO_UI) }?;
            }
            operation.delete(path, sink)
        });
        let places: Vec<_> = said.into_iter().map(Said::place).collect();
        let _bin = CleanBin(places.iter().flatten().cloned().collect());
        assert!(
            matches!(&places[0], Err(FileError::Windows(_))),
            "{places:?}"
        );
        assert!(places[1].is_ok(), "{places:?}");
        assert!(is_there(&files[0]) && !is_there(&files[1]));
        assert_eq!(progress.done(), (1, 1));
    }

    /// The one with admin rights works like this. Nobody has to say yes here, because it has none.
    #[test]
    fn an_engine_in_another_process_tells_what_it_does() {
        let folder = sandbox("other process");
        let to = folder.join("to");
        for name in ["a.txt", "open.txt", "c.txt"] {
            write(&folder.join(name), name);
        }
        write(&folder.join("full").join("d.txt"), "d");
        fs::create_dir(&to).unwrap();
        let held = hold(&folder.join("open.txt"));
        let names = ["a.txt", "open.txt", "c.txt", "full"];
        let files = names.map(|name| (folder.join(name), to.join(name)));
        let (engines, progress) = (Engines::without_rights(), Progress::default());
        let move_to = |operation: &Operation, (from, to): &(PathBuf, PathBuf), sink: &_| {
            operation.move_to(from, to, sink)
        };
        let files = Vec::from_iter(&files);
        let said = each_with(Some(&engines), &files, false, &progress, &move_to);
        drop(held);
        let places: Vec<_> = said.into_iter().map(Said::place).collect();
        for (name, place) in names.iter().zip(&places) {
            match place {
                Ok(place) => assert_eq!(name_of(place), *name),
                Err(why) => assert!(matches!(why, FileError::InUse) && *name == "open.txt"),
            }
        }
        assert!(places[1].is_err());
        assert_eq!(progress.done(), (4, 11));
        assert_eq!(name_of(&progress.place()), "full");
        assert_eq!(tree(&to).len(), 4);
    }

    /// What Windows says first isn't the end of it. The window once said that a folder wasn't made, and
    /// it was there.
    #[test]
    fn a_refused_file_is_done_when_the_job_has_admin_rights() {
        for has_rights in [true, false] {
            let folder = sandbox("second answer");
            let (safe, free) = (folder.join("safe"), folder.join("free"));
            fs::create_dir_all(&free).unwrap();
            write(&safe.join("out.txt"), "out");
            for name in ["a.txt", "b.txt", "c.txt"] {
                write(&folder.join(name), name);
            }
            let files = [
                (folder.join("a.txt"), safe.join("a.txt")),
                (folder.join("b.txt"), free.join("b.txt")),
                (safe.join("out.txt"), free.join("out.txt")),
                (folder.join("c.txt"), safe.join("c.txt")),
            ];
            let protected = protect(&safe);
            let progress = Progress::default();
            *progress.admin() = match has_rights {
                true => Admin::Given(Engines::without_rights()),
                false => Admin::Refused,
            };
            let said = each(&files, false, &progress, |operation, (from, to), sink| {
                // As if the engine in the other process could do more than this one
                if operation.engine.cast::<IClientSecurity>().is_ok() {
                    unprotect(&safe);
                }
                operation.move_to(from, to, sink)
            });
            drop(protected);
            for ((_, to), said) in files.iter().zip(said) {
                let is_refused = !has_rights && !to.ends_with("free\\b.txt");
                match said.place() {
                    Ok(place) => assert!(!is_refused && name_of(&place) == name_of(to)),
                    Err(why) => assert!(is_refused && matches!(why, FileError::Forbidden)),
                }
                assert_eq!(is_there(to), !is_refused, "{to:?}");
            }
        }
    }

    #[test]
    fn the_engine_never_overwrites_and_never_asks_for_admin_rights_itself() {
        let has = |flags: FILEOPERATION_FLAGS, one: FILEOPERATION_FLAGS| flags.0 & one.0 != 0;
        for to_bin in [false, true] {
            let flags = flags(to_bin);
            assert!(has(flags, FOF_RENAMEONCOLLISION));
            assert!(!has(flags, FOFX_SHOWELEVATIONPROMPT));
            assert_eq!(has(flags, FOFX_RECYCLEONDELETE), to_bin);
            assert_eq!(has(flags, FOF_WANTNUKEWARNING), to_bin);
        }
    }

    /// Explorer takes a saved web page and the folder with its pictures for one thing.
    #[test]
    fn a_web_page_goes_without_the_folder_that_belongs_to_it() {
        let folder = sandbox("page");
        let mut bin = CleanBin::default();
        write(&folder.join("page.htm"), "page");
        write(&folder.join("page_files").join("a.png"), "a");
        let done = recycled(&[folder.join("page.htm")], &Progress::default(), &mut bin);
        assert!(done[0].1.is_ok() && !is_there(&folder.join("page.htm")));
        assert!(is_there(&folder.join("page_files").join("a.png")));
    }

    /// Our own code asks the engine to do these when Windows refuses them.
    #[test]
    fn the_engine_can_do_the_same_as_our_own_code() {
        let folder = sandbox("engine");
        let (outside, from, to) = (folder.join("out"), folder.join("from"), folder.join("to"));
        let none = Progress::default();
        write(&outside.join("keep.txt"), "keep");
        for name in ["a.txt", "open.txt", "z.txt"] {
            write(&from.join("sub").join(name), name);
        }
        let held = hold(&from.join("sub").join("open.txt"));
        assert!(matches!(rename(&from, &to), Err(FileError::InUse)));
        let progress = Progress::default();
        let copied = copy(&from, &to, &progress).unwrap();
        assert!(copied.to == to && copied.left_out.is_empty());
        assert_eq!(tree(&to), tree(&from));
        assert_eq!(progress.done(), (5, 18));
        junction(&from.join("link"), &outside);
        assert!(matches!(delete(&from, &none), Err(FileError::InUse)));
        let left = [PathBuf::from("sub"), Path::new("sub").join("open.txt")];
        assert!(tree(&from).into_keys().eq(left));
        drop(held);
        delete(&from, &none).unwrap();
        assert!(!is_there(&from) && is_there(&outside.join("keep.txt")));

        make(&from, true).unwrap();
        make(&from.join("new.txt"), false).unwrap();
        rename(&from.join("new.txt"), &from.join("NEW.txt")).unwrap();
        assert!(tree(&from).into_keys().eq([PathBuf::from("NEW.txt")]));
        // In the middle of a file nothing counts yet, so this stops after some time
        let large = folder.join("large");
        fs::File::create(&large).unwrap().set_len(1 << 30).unwrap();
        let progress = Progress::default();
        let stopped = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(60));
                progress.stop();
            });
            copy(&large, &to.join("large"), &progress)
        });
        assert!(matches!(stopped, Err(FileError::Stopped)), "{stopped:?}");
        assert!(!is_there(&to.join("large")));

        let gone = folder.join("gone").join("a.txt");
        assert!(matches!(make(&gone, false), Err(FileError::Gone)));
        for odd in ["dot.", "nul"] {
            assert!(matches!(
                make(&folder.join(odd), false),
                Err(FileError::BadName)
            ));
        }
    }
}
