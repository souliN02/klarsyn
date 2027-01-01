//! Looking at files before something is done with them. Nothing in here changes anything.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, Metadata},
    io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW,
            GetVolumePathNameW,
        },
        System::{
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
            WindowsProgramming::DRIVE_FIXED,
        },
    },
    core::HSTRING,
};

use crate::{
    error::FileError,
    files::{LeftOut, Progress, place_in},
    folder::exactly,
    shell::{LONGEST, text},
};

/// What there is in a file or a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    /// Files and folders alike, and the folder itself is one of them.
    pub files: u64,
    pub bytes: u64,
    /// Windows' engine can work with every path in it.
    pub fits: bool,
    /// Something in it couldn't be read, so there is more.
    pub is_partial: bool,
}

impl Measured {
    const NOTHING: Self = Self {
        files: 0,
        bytes: 0,
        fits: true,
        is_partial: false,
    };

    fn add(&mut self, path: &Path, data: &Metadata) {
        self.files += 1;
        self.bytes += size(data);
        self.fits = self.fits && fits(path);
    }

    /// A folder that is gone by now isn't missing.
    fn lacks(&mut self, unread: &[LeftOut]) {
        let is_missing = |folder: &LeftOut| !matches!(folder.why, FileError::Gone);
        self.is_partial = unread.iter().any(is_missing);
    }
}

/// Adds up everything in a file or a folder, without following links. `progress` is only there to
/// stop it, and then the numbers are too small.
pub fn measure(path: &Path, progress: &Progress) -> Measured {
    try_measure(path, progress).unwrap_or(Measured::NOTHING)
}

fn try_measure(path: &Path, progress: &Progress) -> io::Result<Measured> {
    let data = fs::symlink_metadata(exactly(path))?;
    let mut all = Measured::NOTHING;
    all.add(path, &data);
    if data.is_dir() {
        let unread = inside(path, progress, |path, data| {
            all.add(path, data);
            true
        });
        all.lacks(&unread);
    }
    Ok(all)
}

/// A file, a link, or a folder with everything in it, the way it was when somebody looked. Whoever
/// agrees to lose files means these, and not what has come since then.
#[derive(Debug)]
pub struct Contents {
    path: PathBuf,
    /// It begins with the file or folder itself, and a folder comes before what is in it.
    pub(crate) all: Vec<(PathBuf, Metadata)>,
    pub(crate) unread: Vec<LeftOut>,
}

impl Contents {
    pub fn of(path: &Path, progress: &Progress) -> Result<Self, FileError> {
        let data = fs::symlink_metadata(exactly(path))?;
        let is_folder = data.is_dir();
        let mut contents = Self {
            path: path.to_owned(),
            all: vec![(path.to_owned(), data)],
            unread: Vec::new(),
        };
        if is_folder {
            contents.unread = inside(path, progress, |path, data| {
                contents.all.push((path.to_owned(), data.clone()));
                true
            });
        }
        Ok(contents)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn size(&self) -> Measured {
        let mut size = Measured::NOTHING;
        for (path, data) in &self.all {
            size.add(path, data);
        }
        size.lacks(&self.unread);
        size
    }

    /// The same files, after the first of them has got another name.
    pub fn moved_to(mut self, to: &Path) -> Self {
        for (path, _) in &mut self.all {
            *path = place_in(path, &self.path, to);
        }
        self.path = to.to_owned();
        self
    }

    /// Whether this is still the same file. For a folder nobody knows that before it is emptied.
    pub fn check_same(&self) -> Result<(), FileError> {
        let now = fs::symlink_metadata(exactly(&self.path))?;
        let what = |data: &Metadata| {
            let date = data.is_file().then(|| data.last_write_time());
            (data.file_type(), size(data), date)
        };
        match self.all.first() {
            Some((_, old)) if what(old) != what(&now) => Err(FileError::Changed),
            _ => Ok(()),
        }
    }

    /// Whether nothing has come since then.
    pub(crate) fn check_nothing_new(&self, progress: &Progress) -> Result<(), FileError> {
        let now = Self::of(&self.path, progress)?;
        let known: HashSet<&Path> = self.all.iter().map(|(path, _)| &**path).collect();
        match now.all.iter().all(|(path, _)| known.contains(&**path)) {
            true => Ok(()),
            false => Err(FileError::Changed),
        }
    }
}

/// The size that a file adds up to. Folders and links have none.
pub(crate) fn size(data: &Metadata) -> u64 {
    if data.is_file() { data.len() } else { 0 }
}

/// Whether Windows' normal functions find this path, and take it as it is. They change names such
/// as `nul` and those with a dot or a space at the end, and would work on another file.
pub(crate) fn fits(path: &Path) -> bool {
    path.as_os_str().encode_wide().count() <= LONGEST
        && std::path::absolute(path).is_ok_and(|same| same == path)
}

/// Shows `see` everything in a folder, and in the folders in it. Links are not followed, and a folder
/// comes before what is in it. When `see` says no to a folder, what is in it is passed over. Gives
/// back what couldn't be read.
pub(crate) fn inside(
    folder: &Path,
    progress: &Progress,
    mut see: impl FnMut(&Path, &Metadata) -> bool,
) -> Vec<LeftOut> {
    let mut unread = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        let read = look_in(&folder, progress, |path, data| {
            if see(&path, data) && data.is_dir() {
                folders.push(path);
            }
        });
        if let Err(why) = read {
            unread.push(LeftOut::new(&folder, why));
            if progress.is_stopped() {
                break;
            }
        }
    }
    unread
}

fn look_in(
    folder: &Path,
    progress: &Progress,
    mut see: impl FnMut(PathBuf, &Metadata),
) -> Result<(), FileError> {
    for item in fs::read_dir(exactly(folder))? {
        progress.go_on()?;
        let item = item?;
        see(folder.join(item.file_name()), &item.metadata()?);
    }
    Ok(())
}

/// Whether two folders are on the same drive. A link counts for the place that it leads to, so for
/// a file or a link of its own, give the folder that it is in.
pub fn is_same_drive(one: &Path, other: &Path) -> bool {
    match (drive_of(one), drive_of(other)) {
        (Ok(one), Ok(other)) => one.eq_ignore_ascii_case(&other),
        _ => false,
    }
}

/// Such as `C:\`, or the folder that another drive was put in.
fn drive_of(folder: &Path) -> io::Result<String> {
    let folder = HSTRING::from(exactly(folder).as_path());
    let mut drive = vec![0; folder.len() + 2];
    // SAFETY: the path ends with a zero, and the call gets the size of `drive` with it.
    unsafe { GetVolumePathNameW(&folder, &mut drive)? };
    // Windows only gives the path the way it was asked when there is no link on the way
    Ok(text(&drive).trim_start_matches(r"\\?\").to_owned())
}

/// Files that were found to go to the Recycle Bin. Only `check_for_bin` can make this, because
/// Windows deletes them for good when they don't fit, and doesn't say so.
#[derive(Debug, Default)]
pub struct Fitting(pub(crate) Vec<(PathBuf, Measured)>);

impl Fitting {
    pub fn files(&self) -> impl Iterator<Item = (&Path, Measured)> {
        self.0.iter().map(|(path, size)| (path.as_path(), *size))
    }
}

/// Why something can't go to the Recycle Bin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoBin {
    /// Alone, or together with the files before it.
    TooLarge,
    /// It is too long, or has a name that Windows' engine can't work with.
    BadPath,
    /// This user may not see everything in the folder, so nobody knows how large it is.
    Unread,
    /// This drive has none, or it was turned off.
    NoBin,
}

#[derive(Debug, Default)]
pub struct Checked {
    pub fitting: Fitting,
    pub others: Vec<(Contents, NoBin)>,
    /// These aren't there any more, or can't be looked at.
    pub failed: Vec<(PathBuf, FileError)>,
}

/// Finds out which files can go to the Recycle Bin. Windows would delete the others for good. After
/// a stop there is nothing in the answer, because then the sizes aren't known.
pub fn check_for_bin(paths: Vec<PathBuf>, progress: &Progress) -> Checked {
    let mut checked = Checked::default();
    let mut bins = HashMap::new();
    for path in paths {
        let size = match try_measure(&path, progress) {
            Ok(size) => size,
            Err(why) => {
                checked.failed.push((path, why.into()));
                continue;
            }
        };
        // The drive that the file is on. When it is a link, that can be another one than it leads to
        let drive = drive_of(path.parent().unwrap_or(&path)).unwrap_or_default();
        let room = bins
            .entry(drive)
            .or_insert_with_key(|drive| room_in_bin(drive));
        match take_room(room, size) {
            Ok(()) => checked.fitting.0.push((path, size)),
            Err(why) => match Contents::of(&path, progress) {
                Ok(contents) => checked.others.push((contents, why)),
                Err(why) => checked.failed.push((path, why)),
            },
        }
    }
    if progress.is_stopped() {
        return Checked::default();
    }
    checked
}

/// `room` is what is left in the bin, or nothing when there is none.
fn take_room(room: &mut Option<u64>, size: Measured) -> Result<(), NoBin> {
    // Windows may count what a file takes on the drive, and that is in steps of 4 KB
    let needed = size.bytes + size.files * 4096;
    match room {
        None => Err(NoBin::NoBin),
        Some(_) if !size.fits => Err(NoBin::BadPath),
        Some(_) if size.is_partial => Err(NoBin::Unread),
        Some(left) if *left < needed => Err(NoBin::TooLarge),
        Some(left) => {
            *left -= needed;
            Ok(())
        }
    }
}

/// How many bytes the Recycle Bin of a drive can hold, or nothing when it has none.
fn room_in_bin(drive: &str) -> Option<u64> {
    let drive = HSTRING::from(drive);
    let (mut volume, mut total) = ([0; 50], 0);
    // SAFETY: the path ends with a zero, and the calls get the size of what is ours to fill in.
    unsafe {
        if GetDriveTypeW(&drive) != DRIVE_FIXED {
            return None;
        }
        GetVolumeNameForVolumeMountPointW(&drive, &mut volume).ok()?;
        GetDiskFreeSpaceExW(&drive, None, Some(&mut total), None).ok()?;
    }
    // Such as `\\?\Volume{b26e7ca9-8435-4cba-a541-da001b0c36ed}\`
    let volume = text(&volume);
    let id = volume
        .trim_start_matches(r"\\?\Volume")
        .trim_end_matches('\\');
    let setting = |name| bin_setting(id, name);
    room(setting("NukeOnDelete"), setting("MaxCapacity"), total)
}

/// Without a setting this takes a bit less than Windows usually does.
fn room(is_off: Option<u32>, megabytes: Option<u32>, total: u64) -> Option<u64> {
    if is_off.is_some_and(|is_off| is_off != 0) {
        return None;
    }
    Some(megabytes.map_or(total / 20, |megabytes| u64::from(megabytes) << 20))
}

fn bin_setting(volume: &str, name: &str) -> Option<u32> {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
    let (key, name) = (
        HSTRING::from(format!(r"{key}\{volume}")),
        HSTRING::from(name),
    );
    let (mut value, mut size) = (0_u32, 4);
    let room = Some((&raw mut value).cast());
    // SAFETY: both names end with a zero, and there is room for the four bytes of a number.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_DWORD,
            None,
            room,
            Some(&mut size),
        )
    };
    read.is_ok().then_some(value)
}

#[cfg(test)]
mod tests {
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::{
        Foundation::HANDLE,
        System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE},
    };

    use super::*;
    use crate::{sandbox, testing::*};

    /// A file that says it is this large, and takes no room.
    fn sparse(path: &Path, size: u64) {
        let file = fs::File::create(path).unwrap();
        // SAFETY: the file is open, and this asks for nothing back.
        unsafe {
            let file = HANDLE(file.as_raw_handle());
            DeviceIoControl(file, FSCTL_SET_SPARSE, None, 0, None, 0, None, None).unwrap();
        }
        file.set_len(size).unwrap();
    }

    fn reasons(checked: &Checked) -> Vec<(&str, NoBin)> {
        let others = checked.others.iter().map(|(contents, why)| {
            let name = contents.path().file_name().unwrap();
            (name.to_str().unwrap(), *why)
        });
        others.collect()
    }

    #[test]
    fn measuring_counts_everything_once_and_follows_nothing() {
        let folder = sandbox("measure");
        let top = folder.join("top");
        write(&top.join("a.txt"), "four");
        write(&top.join("sub").join("nul"), "three");
        junction(&top.join("sub").join("up"), &top);
        junction(&top.join("out"), Path::new(r"C:\Windows"));
        let none = Progress::default();
        let of = |path: &Path| {
            let size = measure(path, &none);
            (size.files, size.bytes, size.fits)
        };
        assert_eq!(of(&top), (6, 9, false)); // because of `nul`
        assert_eq!(of(&top.join("out")), (1, 0, true));
        assert_eq!(of(&top.join("a.txt")), (1, 4, true));
        assert_eq!(of(&top.join("gone")), (0, 0, true));
        assert_eq!(none.done(), (0, 0));
    }

    #[test]
    fn only_paths_that_windows_leaves_as_they_are_fit() {
        let folder = Path::new(r"C:\some folder");
        let longest = "a".repeat(259 - r"C:\some folder\".len());
        for name in ["a.txt", "aux.txt", ".git", "a . b", "Økonomi", &longest] {
            assert!(fits(&folder.join(name)), "{name}");
        }
        for name in [
            "nul",
            "dot.",
            "space ",
            "...",
            " ",
            r"dot.\a.txt",
            &(longest + "a"),
        ] {
            assert!(!fits(&folder.join(name)), "{name}");
        }
        assert!(!fits(Path::new("a.txt")) && !fits(Path::new(r"C:\a\..\b")));
    }

    #[test]
    fn the_same_drive_is_found_through_links_and_long_paths() {
        let folder = sandbox("drive");
        let deep = folder.join("a".repeat(150)).join("b".repeat(150));
        fs::create_dir_all(exactly(&deep)).unwrap();
        junction(&folder.join("link"), &deep);
        let other_case = folder.display().to_string().to_lowercase();
        for same in [
            &deep,
            &folder.join("link"),
            Path::new(&other_case),
            Path::new(r"C:\"),
        ] {
            assert!(is_same_drive(&folder, same), "{same:?}");
        }
        // There are only 26 letters, and a drive that isn't there is never the same
        assert!(!is_same_drive(&folder, Path::new(r"1:\")));
    }

    #[test]
    fn files_that_windows_would_delete_for_good_are_found() {
        let folder = sandbox("fitting");
        let room = room_in_bin(&drive_of(&folder).unwrap()).unwrap();
        assert!(room > 1 << 30, "{room}");
        write(&folder.join("small.txt"), "a");
        sparse(&folder.join("huge.bin"), 1 << 40);
        // Each of these fits, and so do two of them
        for name in ["half 1", "half 2", "half 3"] {
            sparse(&folder.join(name), room / 2 - 100_000);
        }
        write(
            &folder.join("folder").join("a".repeat(250)).join("deep.txt"),
            "a",
        );
        write(&folder.join("dot."), "a");
        let names = [
            "huge.bin",
            "half 1",
            "folder",
            "half 2",
            "half 3",
            "dot.",
            "small.txt",
        ];
        let files = names.map(|name| folder.join(name));
        let checked = check_for_bin(files.to_vec(), &Progress::default());
        let fitting: Vec<_> = checked.fitting.files().collect();
        assert!(
            fitting
                .iter()
                .map(|(path, _)| path)
                .eq([&files[1], &files[3], &files[6]])
        );
        assert_eq!(fitting[2].1, measure(&files[6], &Progress::default()));
        let others = [
            ("huge.bin", NoBin::TooLarge),
            ("folder", NoBin::BadPath),
            ("half 3", NoBin::TooLarge),
            ("dot.", NoBin::BadPath),
        ];
        assert_eq!(reasons(&checked), others);

        // Half a measurement would let files through that are too large
        let stopped = Progress::default();
        stopped.stop();
        let checked = check_for_bin(files.to_vec(), &stopped);
        assert!(checked.fitting.files().next().is_none() && checked.others.is_empty());
    }

    /// Only looks, so nothing is deleted here.
    #[test]
    fn a_folder_that_cannot_be_read_is_not_said_to_fit() {
        let folder = sandbox("unread");
        let secret = folder.join("top").join("secret");
        fs::create_dir_all(&secret).unwrap();
        sparse(&secret.join("huge.bin"), 1 << 40);
        let whose = secret.display().to_string();
        let can_read = fs::read_dir(&secret).is_ok();
        run("icacls", &[&whose, "/deny", "*S-1-1-0:(RD)"]);
        let is_refused = fs::read_dir(&secret).is_err();
        let checked = check_for_bin(vec![folder.join("top")], &Progress::default());
        run("icacls", &[&whose, "/remove:d", "*S-1-1-0"]);
        assert!(can_read && is_refused);
        assert_eq!(reasons(&checked), [("top", NoBin::Unread)]);
    }

    #[test]
    fn a_drive_can_be_without_a_bin() {
        assert_eq!(room(None, None, 2000), Some(100));
        assert_eq!(room(Some(0), Some(3), 2000), Some(3 << 20));
        assert_eq!(room(Some(1), Some(3), 2000), None);
        assert_eq!(room_in_bin(r"1:\"), None);
        assert_eq!(take_room(&mut None, Measured::NOTHING), Err(NoBin::NoBin));
        let checked = check_for_bin(vec![r"1:\a.txt".into()], &Progress::default());
        assert!(matches!(checked.failed[..], [(_, FileError::Gone)]));
    }
}
