//! What is in a folder, and the order that Explorer puts it in.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, Metadata},
    io,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};

use windows::{
    Win32::{
        Foundation::LPARAM,
        Globalization::{LCMAP_SORTKEY, LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS},
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
    },
    core::PCWSTR,
};

/// A file or folder, the way Windows lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    /// Windows' `FILE_ATTRIBUTE_*` flags. A link to a folder has the one for folders too.
    pub attributes: u32,
    /// It only leads to another file or folder, which can be anywhere.
    pub is_link: bool,
    pub size: u64,
    /// In Windows' own steps of a tenth of a microsecond since 1601.
    pub modified: u64,
}

impl Listed {
    fn new(name: &OsStr, data: &Metadata) -> Self {
        Self {
            name: name.to_string_lossy().into_owned(),
            attributes: data.file_attributes(),
            is_link: data.file_type().is_symlink(),
            size: data.file_size(),
            modified: data.last_write_time(),
        }
    }

    pub fn is_folder(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }
}

/// Everything in a folder, in no particular order. Sizes and dates come with the names, so no file
/// is asked for its own.
pub fn read_folder(folder: &Path) -> io::Result<impl Iterator<Item = io::Result<Listed>> + use<>> {
    let items = fs::read_dir(exactly(folder))?;
    Ok(items.map(|item| {
        let item = item?;
        Ok(Listed::new(&item.file_name(), &item.metadata()?))
    }))
}

/// The same for one file or folder. Of a link it says what the link is, and not where it leads to.
pub fn details(path: &Path) -> io::Result<Listed> {
    let data = fs::symlink_metadata(exactly(path))?;
    Ok(Listed::new(path.file_name().unwrap_or_default(), &data))
}

/// Another date than before means that something was made, renamed or deleted in the folder. Asking
/// for it doesn't keep the folder open. While a folder is open, nobody can rename the ones above it.
pub fn folder_date(folder: &Path) -> io::Result<u64> {
    // For a link to a folder this is the date of the folder that it leads to
    Ok(fs::metadata(exactly(folder))?.last_write_time())
}

/// The form of a path that Windows takes as it is, for long paths and names such as `nul`.
pub fn exactly(path: &Path) -> PathBuf {
    let mut exact = OsString::from(r"\\?\");
    // Not as text, because a name can hold half of an emoji. That would become another name
    match way_to(path) {
        Some((Prefix::UNC(computer, share), rest)) => {
            exact.push(r"UNC\");
            exact.push(computer);
            exact.push(r"\");
            exact.push(share);
            exact.push(rest);
        }
        _ => exact.push(path),
    }
    exact.into()
}

/// The other way round. Some programs give paths in that form, and nobody wants to read them.
pub(crate) fn plain(path: PathBuf) -> PathBuf {
    let mut plain = OsString::new();
    match way_to(&path) {
        Some((Prefix::VerbatimDisk(letter), rest)) => {
            plain.push(format!("{}:", char::from(letter)));
            plain.push(rest);
        }
        Some((Prefix::VerbatimUNC(computer, share), rest)) => {
            plain.push(r"\\");
            plain.push(computer);
            plain.push(r"\");
            plain.push(share);
            plain.push(rest);
        }
        _ => return path,
    }
    plain.into()
}

/// The drive or the computer that a path begins with, and what comes after it.
fn way_to(path: &Path) -> Option<(Prefix<'_>, &Path)> {
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Prefix(prefix)) => Some((prefix.kind(), parts.as_path())),
        _ => None,
    }
}

/// The full path with every name as it is written on the disk, so `c:\users` becomes `C:\Users`.
pub fn as_written(path: &Path) -> io::Result<PathBuf> {
    let mut written = PathBuf::new();
    for part in std::path::absolute(path)?.components() {
        let Component::Normal(name) = part else {
            // The drive letter, and the `\` after it
            written.push(part.as_os_str().to_ascii_uppercase());
            continue;
        };
        let wanted = name.to_string_lossy().to_lowercase();
        // Some folders can't be listed, and what is in them can still be opened
        let listed = read_folder(&written).into_iter().flatten().flatten();
        let mut names = listed.map(|item| item.name);
        match names.find(|name| name.to_lowercase() == wanted) {
            Some(name) => written.push(name),
            None => written.push(name),
        }
    }
    Ok(written)
}

/// Bytes that put names in Explorer's order when they are compared. Capitals don't count, "Uge 2"
/// comes before "Uge 10", and a letter such as "Å" goes where the region of this Windows has it.
pub fn sort_key(name: &str) -> Vec<u8> {
    let name: Vec<u16> = name.encode_utf16().collect();
    // Far more than the longest key there is. If Windows says no anyway, the key is empty
    let mut key = vec![0_u16; 8 * name.len() + 64];
    // SAFETY: Windows is told how long both are, and writes a key with one byte per item of `key`.
    let bytes = unsafe {
        LCMapStringEx(
            PCWSTR::null(), // the region that the user has chosen
            LCMAP_SORTKEY | NORM_IGNORECASE.0 | SORT_DIGITSASNUMBERS.0,
            &name,
            Some(&mut key),
            None,
            None,
            LPARAM(0),
        )
    };
    let pairs = key.iter().flat_map(|pair| pair.to_ne_bytes());
    pairs.take(bytes as usize).collect()
}

#[cfg(test)]
mod tests {
    use std::os::windows::ffi::OsStringExt;

    use windows::{
        Win32::{
            System::Com::IBindCtx,
            UI::Shell::{Common::ITEMIDLIST, IShellFolder, SHBindToObject, SHParseDisplayName},
        },
        core::HSTRING,
    };

    use super::*;
    use crate::{sandbox, shell::on_shell_thread, testing::junction};

    fn names(folder: &Path) -> Vec<String> {
        let items = read_folder(folder).unwrap();
        let mut names: Vec<String> = items.map(|item| item.unwrap().name).collect();
        names.sort();
        names
    }

    #[test]
    fn long_and_odd_names_are_listed() {
        let folder = sandbox("list");
        let deep = folder.join("a".repeat(120)).join("b".repeat(120));
        fs::create_dir_all(exactly(&deep.join("folder."))).unwrap();
        for name in ["nul", "Køkken på café.txt", "ends with a dot."] {
            fs::write(exactly(&deep.join(name)), "four").unwrap();
        }
        let all = ["Køkken på café.txt", "ends with a dot.", "folder.", "nul"];
        assert_eq!(names(&deep), all);
        assert_eq!(names(&deep.join("folder.")), [""; 0]);
        let mut items = read_folder(&deep).unwrap().flatten();
        let nul = items.find(|item| item.name == "nul").unwrap();
        assert!(nul.size == 4 && !nul.is_folder() && !nul.is_link);
        assert!(nul.modified > 0);

        // One file on its own says the same as the list, and a link isn't followed
        junction(&deep.join("link"), &folder);
        for item in read_folder(&deep).unwrap().flatten() {
            assert_eq!(details(&deep.join(&item.name)).unwrap(), item);
        }
        assert!(details(&deep.join("link")).unwrap().is_link);

        for missing in [
            read_folder(&folder.join("missing")).err().unwrap(),
            details(&folder.join("missing")).unwrap_err(),
        ] {
            assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        }
    }

    #[test]
    fn a_path_can_go_to_its_exact_form_and_back() {
        let half_an_emoji: OsString = OsStringExt::from_wide(&[0xd83d]);
        for (path, exact) in [
            (r"C:\", r"\\?\C:\"),
            (r"C:\a b\c.", r"\\?\C:\a b\c."),
            (r"\\server\share\", r"\\?\UNC\server\share\"),
            (r"\\server\share\a\nul", r"\\?\UNC\server\share\a\nul"),
        ] {
            for end in [OsStr::new(""), &half_an_emoji] {
                let [path, exact] = [path, exact].map(|start| {
                    let mut path = OsString::from(start);
                    path.push(end);
                    path
                });
                assert_eq!(exactly(path.as_ref()).as_os_str(), exact);
                assert_eq!(plain(exact.into()).as_os_str(), path);
            }
        }
        assert_eq!(plain("a.txt".into()), Path::new("a.txt"));
    }

    #[test]
    fn the_date_tells_when_something_in_the_folder_changed() {
        let folder = sandbox("date");
        let (a, b) = (folder.join("a.txt"), folder.join("b.txt"));
        let mut date = folder_date(&folder).unwrap();
        let steps: [&dyn Fn(); 3] = [
            &|| fs::write(&a, "").unwrap(),
            &|| fs::rename(&a, &b).unwrap(),
            &|| fs::remove_file(&b).unwrap(),
        ];
        for step in steps {
            std::thread::sleep(std::time::Duration::from_millis(20));
            step();
            let now = folder_date(&folder).unwrap();
            assert_ne!(now, date);
            date = now;
        }
    }

    #[test]
    fn a_typed_path_gets_the_names_that_are_on_the_disk() {
        let top = sandbox("written");
        let folder = top.join("Økonomi").join("Skat 2025");
        fs::create_dir_all(&folder).unwrap();
        let typed = folder.display().to_string().replace('\\', "/");
        let typed = typed.to_lowercase() + "/../SKAT 2025/";
        // The way to the sandbox can hold a short name, which stays as it was typed
        let written = as_written(Path::new(&typed)).unwrap();
        assert!(written.ends_with(r"klarsyn-sandbox\written\Økonomi\Skat 2025"));
        assert_eq!(as_written(Path::new("c:/")).unwrap(), Path::new(r"C:\"));
        let missing = folder.join("Not There");
        assert!(as_written(&missing).unwrap().ends_with("Not There"));
    }

    /// Compares the way Explorer does when it sorts a folder by name.
    struct Explorer {
        folder: IShellFolder,
        items: Vec<*mut ITEMIDLIST>,
    }

    impl Explorer {
        fn new(folder: &Path, names: &[String]) -> windows::core::Result<Self> {
            // SAFETY: every text ends with a zero. The few bytes of the lists are left to the end of
            // the test.
            unsafe {
                let mut place = std::ptr::null_mut();
                SHParseDisplayName(&HSTRING::from(folder), None, &mut place, 0, None)?;
                let folder: IShellFolder = SHBindToObject(None, place, None::<&IBindCtx>)?;
                let items = names.iter().map(|name| {
                    let mut item = std::ptr::null_mut();
                    let name = HSTRING::from(name);
                    let none = std::ptr::null_mut();
                    folder.ParseDisplayName(
                        Default::default(),
                        None,
                        &name,
                        None,
                        &mut item,
                        none,
                    )?;
                    Ok(item)
                });
                let items = items.collect::<windows::core::Result<_>>()?;
                Ok(Self { folder, items })
            }
        }

        fn compare(&self, a: usize, b: usize) -> std::cmp::Ordering {
            // SAFETY: both items were made by this folder.
            let answer = unsafe {
                self.folder
                    .CompareIDs(LPARAM(0), self.items[a], self.items[b])
            };
            (answer.0 as i16).cmp(&0)
        }
    }

    #[test]
    fn the_order_is_the_one_that_explorer_has() {
        let folder = sandbox("order");
        for name in [
            "Uge 2.md",
            "uge 10.md",
            "Uge 1.md",
            "uge 02.md",
            "zebra",
            "Zoo",
            "abe",
            "Abe 2",
            "abe 10",
            "æble",
            "Æske",
            "øl",
            "Øre",
            "ål",
            "Århus",
            "aarhus",
            "ost",
            "a-b",
            "ab",
            "a b",
            "a_b",
            ".gitignore",
            "_x",
            "#1",
            "(1)",
            "[1]",
            "1",
            "10",
            "9",
            "é",
            "e",
            "f",
            "it's",
            "its",
            "co-op",
            "coop",
            "~a",
            "!a",
            "a.txt",
            "a (2).txt",
            "a (10).txt",
        ] {
            fs::write(folder.join(name), "").unwrap();
        }
        let names = names(&folder);
        let keys: Vec<Vec<u8>> = names.iter().map(|name| sort_key(name)).collect();
        assert!(keys.iter().all(|key| !key.is_empty()));
        on_shell_thread(|| {
            let explorer = Explorer::new(&folder, &names)?;
            for a in 0..names.len() {
                for b in (0..names.len()).filter(|b| *b != a) {
                    let ours = keys[a].cmp(&keys[b]);
                    assert_eq!(
                        ours,
                        explorer.compare(a, b),
                        "{} and {}",
                        names[a],
                        names[b]
                    );
                }
            }
            Ok(())
        })
        .unwrap();
        assert!(sort_key("Uge 2") < sort_key("uge 10"));
        assert_eq!(sort_key("ZOO"), sort_key("zoo"));
    }
}
