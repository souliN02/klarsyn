//! The clipboard belongs to whoever is using this computer, so the test first moves to a window
//! station of its own, which has its own clipboard. It is one test, because that is for the whole
//! process.
#![allow(clippy::unwrap_used)]

#[path = "../src/testing.rs"]
mod testing;

use std::{
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    slice::from_ref,
    thread,
    time::{Duration, Instant},
};

use klarsyn_winfs::clipboard::{Clipped, clear, files, has_files, number, put_files, put_text};
use testing::*;
use windows::{
    Win32::{
        Foundation::{GENERIC_ALL, HANDLE, HGLOBAL, HWND},
        Storage::FileSystem::GetShortPathNameW,
        System::{
            Com::{IBindCtx, IDataObject},
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize},
            Ole::{
                CF_UNICODETEXT, OleFlushClipboard, OleInitialize, OleSetClipboard, OleUninitialize,
            },
            StationsAndDesktops::{
                CreateDesktopW, CreateWindowStationW, DESKTOP_CONTROL_FLAGS,
                GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation,
                SetThreadDesktop, UOI_NAME,
            },
        },
        UI::{
            Shell::{
                BHID_SFUIObject, CFSTR_SHELLIDLIST, CMF_NORMAL, CMINVOKECOMMANDINFO,
                Common::ITEMIDLIST, IContextMenu, IShellFolder, IShellItem, SHBindToObject,
                SHCreateItemFromParsingName, SHParseDisplayName,
            },
            WindowsAndMessaging::{CreatePopupMenu, DestroyMenu},
        },
    },
    core::{HSTRING, PCWSTR, s, w},
};

fn station() -> String {
    let mut name = [0_u16; 200];
    let size = size_of_val(&name) as u32;
    // SAFETY: the call gets the size of `name` with it.
    unsafe {
        let station = HANDLE(GetProcessWindowStation().unwrap().0);
        let room = Some(name.as_mut_ptr().cast());
        GetUserObjectInformationW(station, UOI_NAME, room, size, None).unwrap();
    }
    let name = String::from_utf16_lossy(&name);
    name.trim_end_matches('\0').to_lowercase()
}

fn leave_the_real_clipboard() {
    // SAFETY: both are new and stay open until the process ends.
    unsafe {
        let station = CreateWindowStationW(PCWSTR::null(), 0, GENERIC_ALL.0, None).unwrap();
        SetProcessWindowStation(station).unwrap();
        let (name, flags) = (w!("klarsyn-clipboard"), DESKTOP_CONTROL_FLAGS(0));
        let desktop = CreateDesktopW(name, None, None, flags, GENERIC_ALL.0, None).unwrap();
        SetThreadDesktop(desktop).unwrap();
    }
    // `WinSta0` is the one with the screen, and with the clipboard that somebody is using
    assert_ne!(station(), "winsta0");
}

/// Puts a file on the clipboard the way Explorer does, by asking the shell for it.
fn copy_like_explorer(folder: &Path, steps: &[&str]) {
    let none = None::<&IBindCtx>;
    // SAFETY: every text ends with a zero, and the thread is set up for the shell and gives that
    // back. The few bytes of the lists are left to the end of the test.
    unsafe {
        OleInitialize(None).unwrap();
        let mut place = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(folder), None, &mut place, 0, None).unwrap();
        let mut folder: IShellFolder = SHBindToObject(None, place, none).unwrap();
        for (n, step) in steps.iter().enumerate() {
            let mut item: *mut ITEMIDLIST = std::ptr::null_mut();
            let none_wanted = std::ptr::null_mut();
            let name = HSTRING::from(*step);
            folder
                .ParseDisplayName(HWND::default(), None, &name, None, &mut item, none_wanted)
                .unwrap();
            if n + 1 < steps.len() {
                folder = folder.BindToObject(item, none).unwrap();
                continue;
            }
            let data: IDataObject = folder
                .GetUIObjectOf(HWND::default(), &[item.cast_const()], None)
                .unwrap();
            OleSetClipboard(&data).unwrap();
            OleFlushClipboard().unwrap();
        }
        drop(folder);
        OleUninitialize();
    }
}

/// On a drive without short names the shell has no list of paths when one of them is too long. Then
/// there is only its own list.
fn forget_the_paths() {
    // SAFETY: the clipboard is open, and the memory is as long as the list that is copied into it.
    unsafe {
        let format = RegisterClipboardFormatW(CFSTR_SHELLIDLIST);
        OpenClipboard(None).unwrap();
        let list = HGLOBAL(GetClipboardData(format).unwrap().0);
        let copy = GlobalAlloc(GMEM_MOVEABLE, GlobalSize(list)).unwrap();
        let place = GlobalLock(copy).cast::<u8>();
        place.copy_from_nonoverlapping(GlobalLock(list).cast(), GlobalSize(list));
        EmptyClipboard().unwrap();
        SetClipboardData(format, Some(HANDLE(copy.0))).unwrap();
        CloseClipboard().unwrap();
    }
}

/// Runs the "Paste" of Explorer's right-click menu in a folder.
fn paste_like_explorer(folder: &Path) {
    // SAFETY: as above, and the menu is given back.
    unsafe {
        OleInitialize(None).unwrap();
        let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(folder), None).unwrap();
        let menu: IContextMenu = folder.BindToHandler(None, &BHID_SFUIObject).unwrap();
        let popup = CreatePopupMenu().unwrap();
        menu.QueryContextMenu(popup, 0, 1, 0x7fff, CMF_NORMAL)
            .unwrap();
        let info = CMINVOKECOMMANDINFO {
            cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
            lpVerb: s!("paste"),
            ..Default::default()
        };
        menu.InvokeCommand(&info).unwrap();
        DestroyMenu(popup).unwrap();
        drop((menu, folder));
        OleUninitialize();
    }
}

fn short_name(path: &Path) -> PathBuf {
    let mut short = [0; 300];
    // SAFETY: the path ends with a zero, and the call gets the size of `short` with it.
    let length = unsafe { GetShortPathNameW(&HSTRING::from(path), Some(&mut short)) };
    String::from_utf16_lossy(&short[..length as usize]).into()
}

fn text_on_clipboard() -> String {
    // SAFETY: the clipboard is open, and the text in it ends with a zero.
    unsafe {
        OpenClipboard(None).unwrap();
        let text = GetClipboardData(CF_UNICODETEXT.0.into()).unwrap();
        let text: *const c_void = GlobalLock(HGLOBAL(text.0));
        let text = PCWSTR(text.cast()).to_string().unwrap();
        CloseClipboard().unwrap();
        text
    }
}

#[test]
fn what_is_put_on_the_clipboard_can_be_read_again() {
    leave_the_real_clipboard();
    clear().unwrap();
    assert!(!has_files());
    assert_eq!(files().unwrap(), None);

    let sandbox = sandbox("clipboard");
    let folder = &long_name(&sandbox);
    let (one, two) = ("a".repeat(150), "b".repeat(150));
    let deep = folder
        .join(&one)
        .join(&two)
        .join("a name that is not short.txt");
    let paths = vec![
        folder.join("Økonomi 😀.txt"),
        folder.join("nul"),
        deep.clone(),
    ];
    paths.iter().for_each(|path| write(path, "text"));
    for is_cut in [false, true] {
        let before = number();
        put_files(&paths, is_cut).unwrap();
        assert!(has_files() && number() != before);
        let paths = paths.clone();
        assert_eq!(files().unwrap(), Some(Clipped { paths, is_cut }));
    }

    // Another program would move this file, so a development build may not hand it over
    let outside = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let before = number();
    let refused = put_files(from_ref(&outside), true).unwrap_err().to_string();
    assert!(
        refused.contains("the sandbox") && number() == before,
        "{refused}"
    );
    put_files(from_ref(&outside), false).unwrap();
    let clipped = Clipped {
        paths: vec![outside],
        is_cut: false,
    };
    assert_eq!(files().unwrap(), Some(clipped));

    put_text("Økonomi 😀\r\nC:\\a").unwrap();
    assert_eq!(text_on_clipboard(), "Økonomi 😀\r\nC:\\a");
    assert!(!has_files());
    assert_eq!(files().unwrap(), None);

    // A short name on purpose, which is what Explorer gives when a path is too long. And what other
    // programs can come up with
    let short = short_name(&paths[0]);
    assert!(short.ends_with("KONOMI~1.TXT"), "{short:?}");
    let odd = [
        short,
        long(&paths[0]),
        "a.txt".into(),
        folder.join("gone~1.txt"),
    ];
    put_files(&odd, false).unwrap();
    let read = [&paths[0], &paths[0], &folder.join("gone~1.txt")].map(|path| path.clone());
    assert_eq!(files().unwrap().unwrap().paths, read);

    // What the shell puts there, also when the path is too long for the usual list of files
    write(&folder.join("short.txt"), "short");
    let only = |path: &Path| {
        Some(Clipped {
            paths: vec![path.into()],
            is_cut: false,
        })
    };
    copy_like_explorer(folder, &["short.txt"]);
    assert!(has_files());
    assert_eq!(files().unwrap(), only(&folder.join("short.txt")));
    copy_like_explorer(folder, &[&one, &two, "a name that is not short.txt"]);
    assert!(has_files());
    assert_eq!(files().unwrap(), only(&deep));
    forget_the_paths();
    assert!(has_files());
    assert_eq!(files().unwrap(), only(&deep));

    // And the shell can paste what we put there
    for is_cut in [false, true] {
        let (from, to) = (
            folder.join("short.txt"),
            folder.join(format!("cut {is_cut}")),
        );
        fs::create_dir(&to).unwrap();
        put_files(from_ref(&from), is_cut).unwrap();
        paste_like_explorer(&to);
        let start = Instant::now();
        let is_done = || is_there(&to.join("short.txt")) && is_there(&from) != is_cut;
        while !is_done() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(is_done(), "cut: {is_cut}");
    }
}
