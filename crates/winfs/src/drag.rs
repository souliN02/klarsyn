//! Files that are dragged into the window or out of it. Every drag is a real one of Windows, also from
//! one of our panes to another.

use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use serde::Serialize;
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, E_NOTIMPL, HWND,
            LPARAM, OLE_E_ADVISENOTSUPPORTED, POINT, POINTL, S_OK,
        },
        Graphics::Gdi::ScreenToClient,
        System::{
            Com::{
                DVASPECT_CONTENT, FORMATETC, IAdviseSink, IBindCtx, IDataObject, IDataObject_Impl,
                IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::{
                CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
                DROPEFFECT_NONE, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl,
                RegisterDragDrop, RevokeDragDrop,
            },
            SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, VIRTUAL_KEY, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
            },
            Shell::{
                IDataObjectAsyncCapability, IDataObjectAsyncCapability_Impl, SHCreateDataObject,
                SHDoDragDrop,
            },
            WindowsAndMessaging::EnumChildWindows,
        },
    },
    core::{AgileReference, BOOL, HRESULT, Ref, Result, implement},
};

use crate::{
    clipboard::{paths_in, with_long_names},
    look::is_same_drive,
    sandbox::check,
};

/// What a drop does with the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Copy,
    Move,
}

/// What happens to the files when they are dropped now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Landing {
    #[serde(rename = "do")]
    pub effect: Effect,
    pub into: PathBuf,
}

/// What happens to files over the window. Places are in pixels of the window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Dragged {
    Over {
        x: i32,
        y: i32,
        files: usize,
        /// Nothing when they can't be dropped here, or when that isn't known yet.
        landing: Option<Landing>,
    },
    /// They are gone again, without a drop.
    Left,
    Dropped {
        x: i32,
        y: i32,
        landing: Landing,
        /// Not for the page, because there can be very many.
        #[serde(skip)]
        paths: Vec<PathBuf>,
    },
}

/// Where files over the window would go. The page and the main thread share this.
#[derive(Clone, Default)]
pub struct Aim(Arc<Mutex<Over>>);

#[derive(Default)]
struct Over {
    paths: Arc<[PathBuf]>,
    aimed: Option<Aimed>,
    /// Goes up with every change, so an answer that comes too late doesn't count.
    turn: u32,
}

/// A folder that these files can go to.
struct Aimed {
    folder: PathBuf,
    /// What happens without Ctrl or Shift.
    usual: Effect,
    /// Not when all of them are in this folder already.
    can_move: bool,
}

impl Aim {
    /// The page says which folder is under the pointer, because only it knows its rows. This can wait
    /// for a drive, so never call it on the main thread.
    pub fn at(&self, folder: Option<PathBuf>) {
        self.find(folder, is_same_drive);
    }

    fn find(&self, folder: Option<PathBuf>, is_same_drive: impl Fn(&Path, &Path) -> bool) {
        let (turn, paths) = {
            let mut over = self.lock();
            over.turn += 1;
            over.aimed = None;
            (over.turn, over.paths.clone())
        };
        let paths: Vec<PathBuf> = paths.iter().map(|path| with_long_names(path)).collect();
        let aimed = folder.and_then(|folder| Aimed::new(folder, &paths, is_same_drive));
        let mut over = self.lock();
        if over.turn == turn {
            over.aimed = aimed;
            over.paths = paths.into();
        }
    }

    /// From now on `tell` hears about all files that are dragged over this window. Must be on the
    /// main thread, and takes the place of every drop target that the window has by now.
    pub fn receive(
        &self,
        window: isize,
        tell: impl Fn(Dragged) + Send + Sync + 'static,
    ) -> io::Result<()> {
        let target = IDropTarget::from(Target {
            window,
            aim: self.clone(),
            tell: Box::new(tell),
        });
        let mut children: Vec<HWND> = Vec::new();
        let found = LPARAM(&raw mut children as isize);
        // SAFETY: `add` is only called before this call is over, and `children` lives longer.
        let _ = unsafe { EnumChildWindows(Some(HWND(window as _)), Some(add), found) };
        let taken = children.into_iter().map(|child| {
            // SAFETY: both calls only take a window, and say so when it is gone. Windows keeps the
            // target alive for as long as it needs it.
            unsafe {
                let _ = RevokeDragDrop(child); // not every window has one
                RegisterDragDrop(child, &target)
            }
        });
        // All of them, also after one that fails
        Ok(taken.fold(Ok(()), Result::and)?)
    }

    fn start(&self, paths: Vec<PathBuf>) {
        let mut over = self.lock();
        let turn = over.turn + 1;
        *over = Over {
            paths: paths.into(),
            aimed: None,
            turn,
        };
    }

    fn lock(&self) -> MutexGuard<'_, Over> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

unsafe extern "system" fn add(window: HWND, found: LPARAM) -> BOOL {
    // SAFETY: `receive` gives its own list, and waits until all windows are in it.
    unsafe { (*(found.0 as *mut Vec<HWND>)).push(window) };
    true.into()
}

impl Aimed {
    /// Nothing when a folder would go into itself. A whole drive can't be dropped either, because it
    /// has no name that its copy could get.
    fn new(
        folder: PathBuf,
        paths: &[PathBuf],
        is_same_drive: impl Fn(&Path, &Path) -> bool,
    ) -> Option<Self> {
        // Windows sees no difference between capitals and small letters
        let small = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
        let into = small(&folder);
        let paths: Vec<PathBuf> = paths.iter().map(|path| small(path)).collect();
        let cannot = |path: &PathBuf| into.starts_with(path) || path.parent().is_none();
        if paths.is_empty() || paths.iter().any(cannot) {
            return None;
        }
        // shortcut: one file speaks for its whole drive letter. Ask for each folder when somebody has
        // a second drive in a folder of the first one, and drags results from both
        let mut letters = HashSet::new();
        let mut others = paths
            .iter()
            .filter(|path| letters.insert(path.components().next()));
        let stays = others.all(|path| is_same_drive(path, &into));
        Some(Self {
            folder,
            usual: if stays { Effect::Move } else { Effect::Copy },
            can_move: paths.iter().any(|path| path.parent() != Some(&into)),
        })
    }
}

impl Over {
    /// `allowed` is what the program that the files come from lets others do with them.
    fn landing(&self, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> Option<Landing> {
        let aimed = self.aimed.as_ref()?;
        let wanted = if keys.contains(MK_CONTROL) {
            Effect::Copy
        } else if keys.contains(MK_SHIFT) {
            Effect::Move
        } else {
            aimed.usual
        };
        if wanted == Effect::Move && !aimed.can_move {
            return None;
        }
        let effect = match wanted {
            Effect::Move if allowed.contains(DROPEFFECT_MOVE) => Effect::Move,
            _ if allowed.contains(DROPEFFECT_COPY) => Effect::Copy,
            _ => return None,
        };
        Some(Landing {
            effect,
            into: aimed.folder.clone(),
        })
    }
}

#[implement(IDropTarget)]
struct Target {
    window: isize,
    aim: Aim,
    tell: Box<dyn Fn(Dragged) + Send + Sync>,
}

impl Target {
    fn place(&self, at: &POINTL) -> (i32, i32) {
        let mut place = POINT { x: at.x, y: at.y };
        // SAFETY: `place` is ours to change.
        let _ = unsafe { ScreenToClient(HWND(self.window as _), &mut place) };
        (place.x, place.y)
    }

    /// Tells where the files are, and gives back what Windows must show at the pointer.
    fn over(&self, keys: MODIFIERKEYS_FLAGS, at: &POINTL, allowed: DROPEFFECT) -> DROPEFFECT {
        let (files, landing) = {
            let over = self.aim.lock();
            (over.paths.len(), over.landing(keys, allowed))
        };
        if files == 0 {
            return DROPEFFECT_NONE;
        }
        let shown = match &landing {
            Some(landing) if landing.effect == Effect::Copy => DROPEFFECT_COPY,
            Some(_) => DROPEFFECT_MOVE,
            None => DROPEFFECT_NONE,
        };
        let (x, y) = self.place(at);
        (self.tell)(Dragged::Over {
            x,
            y,
            files,
            landing,
        });
        shown
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.aim
            .start(data.as_ref().map(paths_in).unwrap_or_default());
        self.DragOver(keys, at, effect)
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: here Windows says what is allowed, and reads the answer after this call.
        unsafe { *effect = self.over(keys, at, *effect) };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.aim.start(Vec::new());
        (self.tell)(Dragged::Left);
        Ok(())
    }

    fn Drop(
        &self,
        _data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: as in `DragOver`.
        let allowed = unsafe { *effect };
        let (landing, paths) = {
            let over = self.aim.lock();
            // The same files that the answer was for
            (over.landing(keys, allowed), over.paths.to_vec())
        };
        self.aim.start(Vec::new());
        // Never say that they were moved, or the other program may delete them. We move them ourselves
        let answer = match &landing {
            Some(landing) if landing.effect == Effect::Copy => DROPEFFECT_COPY,
            _ => DROPEFFECT_NONE,
        };
        // SAFETY: as in `DragOver`.
        unsafe { *effect = answer };
        let (x, y) = self.place(at);
        (self.tell)(landing.map_or(Dragged::Left, |landing| Dragged::Dropped {
            x,
            y,
            landing,
            paths,
        }));
        Ok(())
    }
}

const FILES: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ptd: std::ptr::null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};

/// Files that are ready to be dragged out of the window.
pub struct Outgoing {
    paths: Vec<PathBuf>,
    allowed: DROPEFFECT,
}

impl Outgoing {
    /// This looks at the disk, so never call it on the main thread.
    pub fn new(paths: Vec<PathBuf>) -> Self {
        let can_move = cfg!(feature = "real-files") || paths.iter().all(|path| check(path).is_ok());
        let allowed = if can_move {
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK
        } else {
            DROPEFFECT_COPY // the other program would move real files
        };
        Self { paths, allowed }
    }

    /// Lets Windows drag them, and comes back when that is over. Must be on the main thread. The window
    /// goes on working meanwhile.
    pub fn drag(self) -> io::Result<()> {
        // Somebody let go before this began. Windows would only notice when the mouse moves again. With
        // the buttons swapped, the left one is the right one here
        if !is_held(VK_LBUTTON) && !is_held(VK_RBUTTON) {
            return Ok(());
        }
        was_pressed(VK_ESCAPE); // forgets an older press
        let files = IDataObject::from(Files(AgileReference::new(&data(&self.paths)?)?));
        let source = IDropSource::from(Source);
        // SAFETY: Windows keeps both objects alive for as long as it needs them.
        unsafe { SHDoDragDrop(None, &files, &source, self.allowed)? };
        Ok(())
    }
}

/// The files the way that other programs know them. No disk is asked for it.
fn data(paths: &[PathBuf]) -> Result<IDataObject> {
    // A DROPFILES: where the paths begin, a point and a yes or no that nobody uses, and that the paths
    // have two bytes for each letter
    let mut list: Vec<u16> = vec![20, 0, 0, 0, 0, 0, 0, 0, 1, 0];
    for path in paths {
        list.extend(path.to_string_lossy().encode_utf16().chain([0]));
    }
    list.push(0);
    // SAFETY: the memory is as large as the list, and nobody else knows it until it is full. The object
    // gives it back.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&*list))?;
        let start = GlobalLock(memory).cast::<u16>();
        start.copy_from_nonoverlapping(list.as_ptr(), list.len());
        let _ = GlobalUnlock(memory);
        let medium = STGMEDIUM {
            tymed: FILES.tymed,
            u: STGMEDIUM_0 { hGlobal: memory },
            ..Default::default()
        };
        let data: IDataObject = SHCreateDataObject(None, None, None)?;
        data.SetData(&FILES, &medium, true)?;
        Ok(data)
    }
}

/// The shell's own object does everything except to let others take their time. Without that, our window
/// would stand still until Explorer has copied the files and has all its answers.
#[implement(IDataObject, IDataObjectAsyncCapability)]
struct Files(AgileReference<IDataObject>);

impl IDataObject_Impl for Files_Impl {
    fn GetData(&self, format: *const FORMATETC) -> Result<STGMEDIUM> {
        // SAFETY: whoever calls this gives what the shell's object needs, and it goes on as it came.
        unsafe { self.0.resolve()?.GetData(format) }
    }

    fn GetDataHere(&self, format: *const FORMATETC, medium: *mut STGMEDIUM) -> Result<()> {
        // SAFETY: as above.
        unsafe { self.0.resolve()?.GetDataHere(format, medium) }
    }

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        match self.0.resolve() {
            // SAFETY: as above.
            Ok(data) => unsafe { data.QueryGetData(format) },
            Err(error) => error.code(),
        }
    }

    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
        E_NOTIMPL
    }

    fn SetData(
        &self,
        format: *const FORMATETC,
        medium: *const STGMEDIUM,
        is_theirs: BOOL,
    ) -> Result<()> {
        // SAFETY: as above.
        unsafe { (self.0.resolve()?).SetData(format, medium, is_theirs.as_bool()) }
    }

    fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
        // SAFETY: as above.
        unsafe { self.0.resolve()?.EnumFormatEtc(direction) }
    }

    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

/// Nothing has to wait for the end, because the files stay where they are.
impl IDataObjectAsyncCapability_Impl for Files_Impl {
    fn SetAsyncMode(&self, _: BOOL) -> Result<()> {
        Ok(())
    }

    fn GetAsyncMode(&self) -> Result<BOOL> {
        Ok(true.into())
    }

    fn StartOperation(&self, _: Ref<IBindCtx>) -> Result<()> {
        Ok(())
    }

    fn InOperation(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn EndOperation(&self, _: HRESULT, _: Ref<IBindCtx>, _: u32) -> Result<()> {
        Ok(())
    }
}

fn is_held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: this only reads a key. The same counts for the next one.
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

/// Since the last time that somebody asked, or right now.
fn was_pressed(key: VIRTUAL_KEY) -> bool {
    // SAFETY: as above.
    unsafe { GetAsyncKeyState(i32::from(key.0)) != 0 }
}

/// Says when our own drag is over.
#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        // The key goes to the process of the browser, so Windows doesn't hear of it itself
        if escape.as_bool() || was_pressed(VK_ESCAPE) {
            DRAGDROP_S_CANCEL
        } else if keys.contains(MK_LBUTTON) {
            S_OK
        } else {
            DRAGDROP_S_DROP
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, fs};

    use windows::{
        Win32::{
            System::{Ole::CF_UNICODETEXT, SystemServices::MK_RBUTTON},
            UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName},
        },
        core::{HSTRING, Interface},
    };

    use super::*;
    use crate::{folder::exactly, sandbox, shell::on_shell_thread};

    const NO_KEY: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(0);
    const ALL: DROPEFFECT = DROPEFFECT(7);
    const AT: POINTL = POINTL { x: 30, y: 40 };

    /// Our drop target without a window, and what it has told.
    struct Window {
        target: IDropTarget,
        aim: Aim,
        heard: Arc<Mutex<Vec<Dragged>>>,
    }

    impl Window {
        fn new() -> Self {
            let (aim, heard) = (Aim::default(), Arc::<Mutex<Vec<Dragged>>>::default());
            let told = heard.clone();
            let target = Target {
                window: 0,
                aim: aim.clone(),
                tell: Box::new(move |dragged| told.lock().unwrap().push(dragged)),
            };
            let target = target.into();
            Self { target, aim, heard }
        }

        fn enter(&self, data: &IDataObject) -> DROPEFFECT {
            let mut effect = ALL;
            // SAFETY: `effect` lives longer than the call. The same counts for the others below.
            unsafe { self.target.DragEnter(data, NO_KEY, AT, &mut effect) }.unwrap();
            effect
        }

        fn over(&self, keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> DROPEFFECT {
            let mut effect = allowed;
            // SAFETY: as above.
            unsafe { self.target.DragOver(keys, AT, &mut effect) }.unwrap();
            effect
        }

        fn drop(&self, data: &IDataObject, keys: MODIFIERKEYS_FLAGS) -> DROPEFFECT {
            let mut effect = ALL;
            // SAFETY: as above.
            unsafe { self.target.Drop(data, keys, AT, &mut effect) }.unwrap();
            effect
        }

        fn last(&self) -> Dragged {
            self.heard.lock().unwrap().last().unwrap().clone()
        }
    }

    fn files(paths: &[&str]) -> Vec<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_keys_and_the_drive_decide() {
        let window = Window::new();
        window.enter(&data(&files(&[r"C:\a\Økonomi.txt"])).unwrap());
        let both = MK_CONTROL | MK_SHIFT;
        let only_link = DROPEFFECT_LINK;
        for (is_same, keys, allowed, expected) in [
            (true, NO_KEY, ALL, DROPEFFECT_MOVE),
            (true, MK_LBUTTON, ALL, DROPEFFECT_MOVE),
            (true, MK_CONTROL, ALL, DROPEFFECT_COPY),
            (true, MK_SHIFT, ALL, DROPEFFECT_MOVE),
            (true, both, ALL, DROPEFFECT_COPY),
            (false, NO_KEY, ALL, DROPEFFECT_COPY),
            (false, MK_RBUTTON, ALL, DROPEFFECT_COPY),
            (false, MK_CONTROL, ALL, DROPEFFECT_COPY),
            (false, MK_SHIFT, ALL, DROPEFFECT_MOVE),
            (false, both, ALL, DROPEFFECT_COPY),
            // The other program wants to keep its files
            (true, NO_KEY, DROPEFFECT_COPY, DROPEFFECT_COPY),
            (true, MK_SHIFT, DROPEFFECT_COPY, DROPEFFECT_COPY),
            (true, NO_KEY, DROPEFFECT_MOVE, DROPEFFECT_MOVE),
            (true, MK_CONTROL, DROPEFFECT_MOVE, DROPEFFECT_NONE),
            (false, NO_KEY, DROPEFFECT_MOVE, DROPEFFECT_NONE),
            (true, NO_KEY, only_link, DROPEFFECT_NONE),
            (false, MK_SHIFT, only_link, DROPEFFECT_NONE),
        ] {
            window.aim.find(Some(r"C:\b".into()), |_, _| is_same);
            let case = (is_same, keys, allowed);
            assert_eq!(window.over(keys, allowed), expected, "{case:?}");
            let landing = match expected {
                DROPEFFECT_NONE => None,
                DROPEFFECT_COPY => Some(Effect::Copy),
                _ => Some(Effect::Move),
            };
            let landing = landing.map(|effect| Landing {
                effect,
                into: r"C:\b".into(),
            });
            let (x, y, files) = (AT.x, AT.y, 1);
            let told = Dragged::Over {
                x,
                y,
                files,
                landing,
            };
            assert_eq!(window.last(), told, "{case:?}");
        }
    }

    #[test]
    fn each_drive_is_asked_once() {
        let asked = Cell::new(0);
        let usual = |paths: &[&str]| {
            asked.set(0);
            let aimed = Aimed::new(r"C:\to".into(), &files(paths), |one, other| {
                asked.set(asked.get() + 1);
                one.components().next() == other.components().next()
            });
            aimed.unwrap().usual
        };
        assert_eq!(usual(&[r"c:\a", r"C:\b", r"C:\x\c"]), Effect::Move);
        assert_eq!(asked.get(), 1);
        assert_eq!(usual(&[r"C:\a", r"C:\b", r"D:\a", r"D:\b"]), Effect::Copy);
        assert_eq!(asked.get(), 2);
    }

    #[test]
    fn some_folders_take_nothing() {
        let landing = |paths: &[&str], folder: &str, keys| {
            let aim = Aim::default();
            aim.start(files(paths));
            aim.find(Some(folder.into()), |_, _| true);
            let landing = aim.lock().landing(keys, ALL);
            landing.map(|landing| landing.effect)
        };
        for (paths, folder, usual, with_ctrl) in [
            // Where they are already, and somewhere else
            (&[r"C:\a\b.txt"][..], r"c:\A\", None, Some(Effect::Copy)),
            (&[r"D:\b.txt"], r"D:\", None, Some(Effect::Copy)),
            (
                &[r"C:\a\b.txt", r"C:\c.txt"],
                r"C:\a",
                Some(Effect::Move),
                Some(Effect::Copy),
            ),
            (
                &[r"C:\a\b.txt"],
                r"C:\",
                Some(Effect::Move),
                Some(Effect::Copy),
            ),
            // Into itself, or something in it
            (&[r"C:\a\Økonomi"], r"C:\a\økonomi", None, None),
            (&[r"C:\x", r"C:\a"], r"C:\A\b\c", None, None),
            // The start of a name is another folder
            (
                &[r"C:\a\b"],
                r"C:\a\bc",
                Some(Effect::Move),
                Some(Effect::Copy),
            ),
            (&[r"D:\"], r"C:\a", None, None),
            (&[], r"C:\a", None, None),
        ] {
            let case = (paths, folder);
            assert_eq!(landing(paths, folder, NO_KEY), usual, "{case:?}");
            assert_eq!(landing(paths, folder, MK_SHIFT), usual, "{case:?}");
            assert_eq!(landing(paths, folder, MK_CONTROL), with_ctrl, "{case:?}");
        }
    }

    #[test]
    fn a_drop_before_the_page_has_answered_does_nothing() {
        let window = Window::new();
        let one = data(&files(&[r"C:\a\b.txt"])).unwrap();
        assert_eq!(window.enter(&one), DROPEFFECT_NONE);
        assert_eq!(window.drop(&one, NO_KEY), DROPEFFECT_NONE);
        assert_eq!(window.last(), Dragged::Left);

        // The pointer has moved on while a drive was asked, so that answer is too old
        window.enter(&one);
        window.aim.at(Some(r"C:\y".into()));
        window.aim.find(Some(r"C:\x".into()), |_, _| {
            assert_eq!(window.over(NO_KEY, ALL), DROPEFFECT_NONE);
            window.aim.at(None);
            true
        });
        assert_eq!(window.over(NO_KEY, ALL), DROPEFFECT_NONE);

        // What was aimed at for the last files says nothing about these
        window.aim.at(Some(r"C:\x".into()));
        assert_eq!(window.over(MK_CONTROL, ALL), DROPEFFECT_COPY);
        // SAFETY: nothing is given to this call.
        unsafe { window.target.DragLeave() }.unwrap();
        assert_eq!(window.last(), Dragged::Left);
        assert_eq!(window.over(MK_CONTROL, ALL), DROPEFFECT_NONE);
        assert_eq!(window.enter(&one), DROPEFFECT_NONE);
        assert_eq!(window.drop(&one, MK_CONTROL), DROPEFFECT_NONE);
        // An answer that comes when they are gone
        window.aim.at(Some(r"C:\x".into()));
        assert_eq!(window.over(MK_CONTROL, ALL), DROPEFFECT_NONE);
    }

    #[test]
    fn a_drop_never_says_that_files_were_moved() {
        let window = Window::new();
        let paths = files(&[r"C:\a\Økonomi.txt", r"C:\a\b"]);
        let two = data(&paths).unwrap();
        for (keys, effect, expected) in [
            (NO_KEY, Effect::Move, DROPEFFECT_NONE),
            (MK_SHIFT, Effect::Move, DROPEFFECT_NONE),
            (MK_CONTROL, Effect::Copy, DROPEFFECT_COPY),
        ] {
            window.enter(&two);
            window.aim.find(Some(r"C:\x".into()), |_, _| true);
            assert_eq!(window.drop(&two, keys), expected);
            let dropped = Dragged::Dropped {
                x: AT.x,
                y: AT.y,
                landing: Landing {
                    effect,
                    into: r"C:\x".into(),
                },
                paths: paths.clone(),
            };
            assert_eq!(window.last(), dropped);
        }
    }

    #[test]
    fn every_path_arrives_as_it_was() {
        let long = format!(r"C:\{}\{}.txt", "ø".repeat(200), "b".repeat(200));
        let all = files(&[r"C:\Økonomi\å 😀.txt", &long, r"\\server\share\a.txt"]);
        assert_eq!(paths_in(&data(&all).unwrap()), all);
        let odd = files(&[&format!(r"\\?\{long}"), r"a.txt", r"\\?\UNC\s\t\a"]);
        let read = files(&[&long, r"\\s\t\a"]);
        assert_eq!(paths_in(&data(&odd).unwrap()), read);
    }

    /// This is what Explorer gives to others: short names, because the path is too long.
    #[test]
    fn long_paths_from_explorer_arrive_with_their_names() {
        let sandbox = sandbox("drag");
        let folder = sandbox.join("ø".repeat(150)).join("b".repeat(150));
        fs::create_dir_all(exactly(&folder)).unwrap();
        let file = folder.join("Økonomi.txt");
        fs::write(exactly(&file), "").unwrap();
        let told = on_shell_thread(|| {
            // SAFETY: the path ends with a zero.
            let explorers: IDataObject = unsafe {
                let item: IShellItem =
                    SHCreateItemFromParsingName(&HSTRING::from(&*file), None::<&IBindCtx>)?;
                item.BindToHandler(None, &BHID_DataObject)?
            };
            let window = Window::new();
            window.enter(&explorers);
            window.aim.find(Some(r"C:\x".into()), |_, _| true);
            window.drop(&explorers, NO_KEY);
            Ok(window.last())
        });
        let Dragged::Dropped { paths, .. } = told.unwrap() else {
            panic!("nothing was dropped");
        };
        // The way to the sandbox can have short names too
        assert_eq!(paths, [with_long_names(&file)]);
        assert!(paths[0].ends_with("Økonomi.txt"));
    }

    /// Only with this does Explorer let our window go on while it copies.
    #[test]
    fn others_may_take_their_time() {
        let sent = files(&[r"C:\a\Økonomi.txt"]);
        let read = on_shell_thread(|| {
            let files = IDataObject::from(Files(AgileReference::new(&data(&sent)?)?));
            // SAFETY: nothing is given to this call.
            let can_wait = unsafe { files.cast::<IDataObjectAsyncCapability>()?.GetAsyncMode()? };
            Ok((can_wait.as_bool(), paths_in(&files)))
        });
        assert_eq!(read.unwrap(), (true, sent));
    }

    #[test]
    fn a_text_is_no_file() {
        let text = data(&files(&[r"C:\a.txt"])).unwrap();
        // SAFETY: the medium goes straight on to the other object, which gives it back.
        let text = unsafe {
            let mut medium = text.GetData(&FILES).unwrap();
            medium.pUnkForRelease = Default::default();
            let format = FORMATETC {
                cfFormat: CF_UNICODETEXT.0,
                ..FILES
            };
            let data: IDataObject = SHCreateDataObject(None, None, None).unwrap();
            data.SetData(&format, &medium, true).unwrap();
            data
        };
        let window = Window::new();
        assert_eq!(window.enter(&text), DROPEFFECT_NONE);
        window.aim.at(Some(r"C:\x".into()));
        assert_eq!(window.over(MK_CONTROL, ALL), DROPEFFECT_NONE);
        assert!(window.heard.lock().unwrap().is_empty());
        assert_eq!(window.drop(&text, NO_KEY), DROPEFFECT_NONE);
    }

    #[test]
    fn other_programs_may_only_move_what_is_in_the_sandbox() {
        let sandbox = sandbox("drag out");
        let ours = sandbox.join("a.txt");
        fs::write(&ours, "").unwrap();
        let windows = PathBuf::from(r"C:\Windows\explorer.exe");
        assert_eq!(Outgoing::new(vec![ours.clone()]).allowed, ALL);
        let allowed = Outgoing::new(vec![ours, windows]).allowed;
        let expected = if cfg!(feature = "real-files") {
            ALL
        } else {
            DROPEFFECT_COPY
        };
        assert_eq!(allowed, expected);
    }

    #[test]
    fn a_drag_ends_when_the_button_is_let_go() {
        let source = IDropSource::from(Source);
        // SAFETY: nothing but numbers is given to this call.
        let ask = |escape: bool, keys| unsafe { source.QueryContinueDrag(escape, keys) };
        assert_eq!(ask(false, MK_LBUTTON | MK_CONTROL), S_OK);
        assert_eq!(ask(true, MK_LBUTTON), DRAGDROP_S_CANCEL);
        assert_eq!(ask(false, MK_CONTROL), DRAGDROP_S_DROP);
    }

    /// What comes of a program that gives these bytes as its list of files.
    fn files_from(bytes: &[u8]) -> Vec<PathBuf> {
        // SAFETY: the memory is as large as `bytes`, and the object gives it back.
        let data: IDataObject = unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            let start = GlobalLock(memory).cast::<u8>();
            if !start.is_null() {
                start.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
                let _ = GlobalUnlock(memory);
            }
            let medium = STGMEDIUM {
                tymed: FILES.tymed,
                u: STGMEDIUM_0 { hGlobal: memory },
                ..Default::default()
            };
            let data: IDataObject = SHCreateDataObject(None, None, None).unwrap();
            data.SetData(&FILES, &medium, true).unwrap();
            data
        };
        paths_in(&data)
    }

    /// Windows believes what is in it, and then the whole program would end here.
    #[test]
    fn a_broken_list_of_files_has_no_files() {
        let list = |start: u32, is_wide: u32, paths: &[u8]| {
            let numbers = [start, 0, 0, 0, is_wide].map(u32::to_le_bytes);
            files_from(&[&numbers.concat(), paths].concat())
        };
        let text = "C:\\a\0C:\\b\0\0";
        let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let files = [r"C:\a", r"C:\b"].map(PathBuf::from);
        assert_eq!(list(20, 1, &wide), files);
        assert_eq!(list(20, 0, text.as_bytes()), files);

        let none = [""; 0].map(PathBuf::from);
        assert_eq!(list(0x7fff_ff00, 1, &wide), none);
        assert_eq!(list(20, 1, &wide[..wide.len() - 2]), none);
        assert_eq!(list(20, 0, &text.as_bytes()[..9]), none);
        assert_eq!(files_from(&[20; 8]), none);
    }
}
