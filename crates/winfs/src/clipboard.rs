//! Files and text on the clipboard, so they can be copied in Klarsyn and pasted in Explorer, and the
//! other way round.

use std::{
    ffi::OsString,
    io, mem,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    slice, thread,
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        Storage::FileSystem::GetLongPathNameW,
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber,
                IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
                SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{
                CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_MOVE, OleGetClipboard,
                OleInitialize, OleUninitialize, ReleaseStgMedium,
            },
        },
        UI::Shell::{
            CFSTR_PREFERREDDROPEFFECT, CFSTR_SHELLIDLIST, DragQueryFileW, HDROP, IShellItemArray,
            SHCreateShellItemArrayFromDataObject,
        },
    },
    core::{HSTRING, PCWSTR, Result as Answer},
};

use crate::{
    error::FileError,
    folder::{exactly, plain},
    sandbox,
    shell::{on_shell_thread, path_of},
};

/// The files on the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clipped {
    /// There are none when it is something that looks like files and isn't on a drive, such as a part
    /// of a zip file.
    pub paths: Vec<PathBuf>,
    /// They move when they are pasted.
    pub is_cut: bool,
}

/// Puts files on the clipboard. Whoever pastes files that were cut moves them, so then they must be
/// files that Klarsyn may change itself.
pub fn put_files(paths: &[PathBuf], is_cut: bool) -> Result<(), FileError> {
    if is_cut {
        paths.iter().try_for_each(|path| sandbox::check(path))?;
    }
    let effect = if is_cut {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    };
    // `DROPFILES`: where the paths start, two numbers and a switch for a place on the screen, and
    // that they are in UTF-16
    let mut list: Vec<u8> = [20_u32, 0, 0, 0, 1].map(u32::to_le_bytes).concat();
    for path in paths {
        list.extend(units(path.as_os_str().encode_wide()));
    }
    list.extend([0, 0]);
    let clipboard = Clipboard::open()?;
    clipboard.put(CF_HDROP.0.into(), &list)?;
    clipboard.put(format(CFSTR_PREFERREDDROPEFFECT), &effect.0.to_le_bytes())?;
    Ok(())
}

pub fn put_text(text: &str) -> io::Result<()> {
    let text: Vec<u8> = units(text.encode_utf16()).collect();
    Ok(Clipboard::open()?.put(CF_UNICODETEXT.0.into(), &text)?)
}

/// Takes everything off the clipboard, so files that were cut can't be pasted twice.
pub fn clear() -> io::Result<()> {
    Clipboard::open()?;
    Ok(())
}

/// The bytes of a text, with the zero at the end.
fn units(text: impl Iterator<Item = u16>) -> impl Iterator<Item = u8> {
    text.chain([0]).flat_map(u16::to_le_bytes)
}

/// The clipboard while it is ours. It is empty at first.
struct Clipboard;

impl Clipboard {
    fn open() -> Answer<Self> {
        // SAFETY: it is closed again when `Self` goes away.
        patiently(|| unsafe { OpenClipboard(None) })?;
        let clipboard = Self;
        // SAFETY: the clipboard is open.
        unsafe { EmptyClipboard()? };
        Ok(clipboard)
    }

    fn put(&self, format: u32, bytes: &[u8]) -> Answer<()> {
        // SAFETY: the memory is as long as `bytes`, and it is ours until the clipboard has taken it.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let place = GlobalLock(memory).cast::<u8>();
            if !place.is_null() {
                place.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
                let _ = GlobalUnlock(memory); // it also says "no" when all went well
                if SetClipboardData(format, Some(HANDLE(memory.0))).is_ok() {
                    return Ok(());
                }
            }
            let error = windows::core::Error::from_thread();
            let _ = GlobalFree(Some(memory));
            Err(error)
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: `open` has opened it.
        let _ = unsafe { CloseClipboard() };
    }
}

/// Another program can have the clipboard open for a moment.
fn patiently<T>(attempt: impl Fn() -> Answer<T>) -> Answer<T> {
    for _ in 0..20 {
        if let Ok(done) = attempt() {
            return Ok(done);
        }
        thread::sleep(Duration::from_millis(10));
    }
    attempt()
}

fn format(name: PCWSTR) -> u32 {
    // SAFETY: the name ends with a zero.
    unsafe { RegisterClipboardFormatW(name) }
}

/// Another number than before means that something else is on the clipboard.
pub fn number() -> u32 {
    // SAFETY: the call takes nothing and gives back a number.
    unsafe { GetClipboardSequenceNumber() }
}

/// Whether there is something to paste.
pub fn has_files() -> bool {
    let formats = [CF_HDROP.0.into(), format(CFSTR_SHELLIDLIST)];
    // SAFETY: the call takes a number and doesn't open the clipboard.
    let is_there = |format| unsafe { IsClipboardFormatAvailable(format) }.is_ok();
    formats.into_iter().any(is_there)
}

pub fn files() -> io::Result<Option<Clipped>> {
    on_shell_thread(|| {
        // SAFETY: the clipboard needs this, and it is given back when everything is let go of.
        unsafe { OleInitialize(None)? };
        let clipped = clipped();
        // SAFETY: it belongs to the call above.
        unsafe { OleUninitialize() };
        clipped
    })
}

fn clipped() -> Answer<Option<Clipped>> {
    // SAFETY: the thread is ready for it.
    let data = patiently(|| unsafe { OleGetClipboard() })?;
    let paths = paths_in(&data);
    if paths.is_empty() && !has_files() {
        return Ok(None);
    }
    let paths = paths.iter().map(|path| with_long_names(path)).collect();
    let effect = with_memory(&data, format(CFSTR_PREFERREDDROPEFFECT), bytes_of);
    // Without an answer, or with both, the originals stay
    let effect = effect.and_then(|effect| effect.first().copied());
    let effect = u32::from(effect.unwrap_or_default());
    let is_cut = effect & (DROPEFFECT_MOVE.0 | DROPEFFECT_COPY.0) == DROPEFFECT_MOVE.0;
    Ok(Some(Clipped { paths, is_cut }))
}

/// The files that another program hands over, on the clipboard or by dragging. Some of the names can
/// be short ones, see `with_long_names`. Only for a thread that was set up for the shell.
pub(crate) fn paths_in(data: &IDataObject) -> Vec<PathBuf> {
    let paths = with_memory(data, CF_HDROP.0.into(), |memory| {
        let is_whole = is_whole(&bytes_of(memory));
        is_whole.then(|| listed(HDROP(memory.0)))
    });
    // On a drive without short names there is no such list when one of the paths is too long
    let paths = paths.flatten().filter(|paths| !paths.is_empty());
    let paths = paths.or_else(|| items_in(data).ok()).unwrap_or_default();
    let paths = paths.into_iter().map(plain);
    paths.filter(|path| path.is_absolute()).collect()
}

fn items_in(data: &IDataObject) -> Answer<Vec<PathBuf>> {
    // SAFETY: the data and the list are alive, and the list is only asked for what it has.
    unsafe {
        let items: IShellItemArray = SHCreateShellItemArrayFromDataObject(data)?;
        let items = (0..items.GetCount()?).map(|n| items.GetItemAt(n));
        Ok(items.filter_map(|item| path_of(&item.ok()?)).collect())
    }
}

/// Lets `read` look at one format of the data, if it is there.
fn with_memory<T>(data: &IDataObject, format: u32, read: impl FnOnce(HGLOBAL) -> T) -> Option<T> {
    let wanted = FORMATETC {
        cfFormat: format as u16,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    // SAFETY: `wanted` asks for memory, so that is what comes. It is given back after reading.
    unsafe {
        let mut medium = data.GetData(&wanted).ok()?;
        let done = (medium.tymed == wanted.tymed).then(|| read(medium.u.hGlobal));
        ReleaseStgMedium(&mut medium);
        done
    }
}

fn bytes_of(memory: HGLOBAL) -> Vec<u8> {
    // SAFETY: the memory is alive, and Windows says how much there is of it.
    unsafe {
        let place = GlobalLock(memory).cast::<u8>();
        if place.is_null() {
            return Vec::new();
        }
        let bytes = slice::from_raw_parts(place, GlobalSize(memory)).to_vec();
        let _ = GlobalUnlock(memory);
        bytes
    }
}

/// Windows believes whoever has made the list, and would also look for paths outside of it. That
/// ends the whole program.
fn is_whole(list: &[u8]) -> bool {
    // As in `put_files`
    let number = |at: usize| {
        let bytes = list.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let (Some(start), Some(is_wide)) = (number(0), number(16)) else {
        return false;
    };
    let paths = list.get(start as usize..).unwrap_or_default();
    let mut letters = paths.chunks_exact(if is_wide == 0 { 1 } else { 2 });
    // Every path ends with a zero, and the list with an empty path
    let mut is_path_over = true;
    letters.any(|letter| {
        let is_zero = letter.iter().all(|byte| *byte == 0);
        mem::replace(&mut is_path_over, is_zero) && is_zero
    })
}

fn listed(files: HDROP) -> Vec<PathBuf> {
    // SAFETY: the list is alive. This number asks how many files there are.
    let count = unsafe { DragQueryFileW(files, u32::MAX, None) };
    let paths = (0..count).map(|n| {
        // SAFETY: as above. Without room for the path, the answer is how long it is.
        let length = unsafe { DragQueryFileW(files, n, None) } as usize;
        let mut path = vec![0; length + 1];
        // SAFETY: as above. The call gets the size of `path` with it.
        unsafe { DragQueryFileW(files, n, Some(&mut path)) };
        OsString::from_wide(&path[..length]).into()
    });
    paths.collect()
}

/// Explorer gives short names such as `OEKONO~1.TXT` when a path has more than 259 characters, and
/// the file would keep that name after it is pasted. This looks at the disk, so never call it on the
/// main thread.
pub(crate) fn with_long_names(path: &Path) -> PathBuf {
    if !path.to_string_lossy().contains('~') {
        return path.to_owned();
    }
    let short = HSTRING::from(exactly(path).as_path());
    // SAFETY: the path ends with a zero. The first call says how much room the second one needs.
    let (long, length) = unsafe {
        let mut long = vec![0; GetLongPathNameW(&short, None) as usize];
        let length = GetLongPathNameW(&short, Some(&mut long)) as usize;
        (long, length)
    };
    // When the file is gone there is no answer
    match long.get(..length) {
        Some(long) if length > 0 => plain(OsString::from_wide(long).into()),
        _ => path.to_owned(),
    }
}
