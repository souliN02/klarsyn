//! The Windows calls about files and drives that Rust's own library doesn't have. All of them only
//! read, except the ones that make and remove the folder for the saved index.

use std::{
    fs::{self, File},
    io,
    mem::offset_of,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
};

use klarsyn_core::Details;
use windows::{
    Wdk::Storage::FileSystem::{
        FILE_LINK_ENTRY_INFORMATION, FILE_LINKS_INFORMATION, FileHardLinkInformation,
        NtQueryInformationFile,
    },
    Win32::{
        Foundation::{
            ERROR_ALREADY_EXISTS, HANDLE, HLOCAL, LUID, LocalFree, STATUS_BUFFER_OVERFLOW,
        },
        Security::{
            AdjustTokenPrivileges,
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW,
                ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
                SDDL_REVISION_1, SE_FILE_OBJECT,
            },
            DACL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
            OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SE_BACKUP_NAME, SE_PRIVILEGE_ENABLED,
            SECURITY_ATTRIBUTES, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        },
        Storage::FileSystem::{
            BusTypeUsb, CreateDirectoryW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FileIdType, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
            OpenFileById,
        },
        System::{
            Com::CoTaskMemFree,
            IO::{DeviceIoControl, IO_STATUS_BLOCK},
            Ioctl::{
                IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
                STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
            WindowsProgramming::DRIVE_FIXED,
        },
        UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{GUID, HSTRING, Owned, PWSTR},
};

/// Finds files on one drive by their id.
pub struct Files(File);

impl Files {
    /// Windows takes any open file or folder to know which drive is meant, or the drive itself.
    pub fn on_the_drive_of(file: File) -> Self {
        Self(file)
    }

    /// `None` when the file is gone.
    pub fn details(&self, id: u64) -> Option<Details> {
        details(&self.open(id)?)
    }

    /// Every name of the file, each with the id of its folder. `None` when the file is gone.
    pub fn names(&self, id: u64) -> Option<(Vec<(u64, String)>, Details)> {
        let file = self.open(id)?;
        // Most files have one name. The most NTFS allows is 1,024 of half a kilobyte each
        for bytes in [1 << 11, 1 << 14, 1 << 17, 1 << 20] {
            let mut buffer = vec![0_u64; bytes / 8];
            let mut status = IO_STATUS_BLOCK::default();
            // SAFETY: the buffer is as large as the call is told and aligned for the 64-bit ids in
            // it, and the file stays open until the end of this function.
            let result = unsafe {
                NtQueryInformationFile(
                    HANDLE(file.as_raw_handle()),
                    &mut status,
                    buffer.as_mut_ptr().cast(),
                    bytes as u32,
                    FileHardLinkInformation,
                )
            };
            if result != STATUS_BUFFER_OVERFLOW {
                result.ok().ok()?;
                let bytes: Vec<u8> = buffer.iter().flat_map(|part| part.to_ne_bytes()).collect();
                return Some((read_links(&bytes)?, details(&file)?));
            }
        }
        None
    }

    fn open(&self, id: u64) -> Option<File> {
        let descriptor = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: FileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 },
        };
        // No access rights are asked for, so the content can't be read and nobody is locked out.
        // A link is opened itself, and not what it points to.
        // SAFETY: the descriptor lives until the call is over, and our own file is open.
        let handle = unsafe {
            OpenFileById(
                HANDLE(self.0.as_raw_handle()),
                &descriptor,
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            )
        };
        // SAFETY: the handle was made just now, and only this `File` closes it.
        Some(unsafe { File::from_raw_handle(handle.ok()?.0) })
    }
}

fn details(file: &File) -> Option<Details> {
    let data = file.metadata().ok()?;
    Some(Details {
        size: data.file_size(),
        // Windows counts tenths of microseconds since 1601
        modified: seconds((data.last_write_time() / 10_000_000) as i64 - 11_644_473_600),
        attributes: data.file_attributes(),
        old: false,
    })
}

/// The index keeps dates between 1970 and 2106. Others become the nearest one.
pub fn seconds(since_1970: i64) -> u32 {
    since_1970.clamp(0, u32::MAX.into()) as u32
}

/// Reads the list Windows made. `None` if a number in it points outside the list.
fn read_links(bytes: &[u8]) -> Option<Vec<(u64, String)>> {
    let number = |at: usize| Some(u32::from_ne_bytes(*bytes.get(at..)?.first_chunk()?) as usize);
    let mut names = Vec::new();
    let mut entry = offset_of!(FILE_LINKS_INFORMATION, Entry);
    for _ in 0..number(offset_of!(FILE_LINKS_INFORMATION, EntriesReturned))? {
        let parent = entry + offset_of!(FILE_LINK_ENTRY_INFORMATION, ParentFileId);
        let parent = u64::from_ne_bytes(*bytes.get(parent..)?.first_chunk()?);
        let length = number(entry + offset_of!(FILE_LINK_ENTRY_INFORMATION, FileNameLength))?;
        let name = entry + offset_of!(FILE_LINK_ENTRY_INFORMATION, FileName);
        let name = bytes.get(name..name + 2 * length)?.as_chunks().0;
        let name: Vec<u16> = name.iter().map(|unit| u16::from_ne_bytes(*unit)).collect();
        names.push((parent, String::from_utf16_lossy(&name)));
        entry += number(entry + offset_of!(FILE_LINK_ENTRY_INFORMATION, NextEntryOffset))?;
    }
    Some(names)
}

/// Where Windows keeps something, such as `FOLDERID_ProgramData`.
pub fn known_folder(id: &GUID) -> windows::core::Result<PathBuf> {
    // SAFETY: Windows made the text, which ends with a zero, and it is given back right after it
    // was copied.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let copy = PathBuf::from(String::from_utf16_lossy(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Ok(copy)
    }
}

/// The NTFS drives that are built in, such as `C:`. USB drives can be pulled out, and an open drive
/// can't, so those must be handled in another way.
pub fn internal_drives() -> Vec<String> {
    // SAFETY: the call takes nothing and gives back a number.
    let known = unsafe { GetLogicalDrives() };
    let letters = ('A'..='Z').enumerate();
    let letters = letters.filter(|(bit, _)| known >> bit & 1 == 1);
    let drives = letters.map(|(_, letter)| format!("{letter}:"));
    drives.filter(|drive| is_internal(drive)).collect()
}

fn is_internal(drive: &str) -> bool {
    let top = HSTRING::from(format!("{drive}\\"));
    let mut system = [0; 16];
    // SAFETY: the path ends with a zero, and the call gets the size of `system` with it.
    let (kind, known) = unsafe {
        let known = GetVolumeInformationW(&top, None, None, None, None, Some(&mut system));
        (GetDriveTypeW(&top), known)
    };
    kind == DRIVE_FIXED
        && known.is_ok()
        && String::from_utf16_lossy(&system).trim_end_matches('\0') == "NTFS"
        && !is_usb(drive).unwrap_or(false)
}

/// Windows calls most USB hard drives "fixed", so this asks how the drive is connected.
fn is_usb(drive: &str) -> io::Result<bool> {
    // Asking needs no access rights to the drive itself
    let drive = File::options()
        .access_mode(0)
        .open(format!(r"\\.\{drive}"))?;
    let question = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    // The names of the maker and the model come after the part that is read here
    let mut answer = [0_u64; 128];
    // SAFETY: both sizes are right, both buffers live until the call is over, and the drive is open.
    unsafe {
        DeviceIoControl(
            HANDLE(drive.as_raw_handle()),
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const question).cast()),
            size_of_val(&question) as u32,
            Some(answer.as_mut_ptr().cast()),
            size_of_val(&answer) as u32,
            Some(&mut 0),
            None,
        )?
    };
    // SAFETY: the buffer is larger than the struct and aligned for it, and zeros are valid in it.
    let answer = unsafe { &*answer.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
    Ok(answer.BusType == BusTypeUsb)
}

/// Lets this program see into folders that are closed even to administrators. Backup programs use
/// the same right, and it is only good for reading.
pub fn see_every_folder() -> windows::core::Result<()> {
    let mut token = HANDLE::default();
    // SAFETY: the handle of our own process is always valid, and `token` is ours to fill in.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token)? };
    // SAFETY: the token was opened just now, and only this owner closes it.
    let token = unsafe { Owned::new(token) };
    let mut backup = LUID::default();
    // SAFETY: the name is a constant with a zero at the end, and `backup` is ours to fill in.
    unsafe { LookupPrivilegeValueW(None, SE_BACKUP_NAME, &mut backup)? };
    let privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: backup,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    // SAFETY: `privileges` holds the one item it says it does, and the token is open.
    unsafe { AdjustTokenPrivileges(*token, false, Some(&privileges), 0, None, None) }
}

/// Owned by the administrators, who can open it together with Windows itself. Nobody else can.
const LOCKED: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// Turns the short form of who may do what into the form that Windows' functions take.
pub fn rights(text: &str) -> windows::core::Result<Owned<HLOCAL>> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the text ends with a zero, and `descriptor` is ours to fill in.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(text),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?
    };
    // SAFETY: Windows made this memory with `LocalAlloc`, and only this owner frees it.
    Ok(unsafe { Owned::new(HLOCAL(descriptor.0)) })
}

/// For making something with these rights. It can't be used after `rights` is gone.
pub fn attributes(rights: &Owned<HLOCAL>) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: rights.0,
        bInheritHandle: false.into(),
    }
}

/// Makes a folder that only Windows and administrators can open. Any program can make folders in
/// `C:\ProgramData`, so one that is already there must have exactly these rights. Otherwise
/// another program could have put a false index in it.
pub fn make_locked_folder(path: &Path) -> io::Result<()> {
    let rights = rights(LOCKED)?;
    // SAFETY: the path ends with a zero, and the rights live until the end of this function.
    let made = unsafe { CreateDirectoryW(&HSTRING::from(path), Some(&attributes(&rights))) };
    match made {
        Err(error) if error.code() == ERROR_ALREADY_EXISTS.to_hresult() => {
            if is_locked_folder(path)? {
                return Ok(());
            }
            let reason = format!("{} was made by another program", path.display());
            Err(io::Error::new(io::ErrorKind::PermissionDenied, reason))
        }
        other => Ok(other?),
    }
}

/// Removes the folder with everything in it, but only if it is the one that this program made.
pub fn remove_locked_folder(path: &Path) -> io::Result<()> {
    match is_locked_folder(path) {
        Ok(true) => fs::remove_dir_all(path),
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A link counts as a folder nowhere in Rust's library, so this says no to those too.
fn is_locked_folder(path: &Path) -> io::Result<bool> {
    Ok(fs::symlink_metadata(path)?.is_dir() && rights_of(path)? == LOCKED)
}

/// Who owns a folder and who can open it, in the same short form as `LOCKED`.
fn rights_of(path: &Path) -> windows::core::Result<String> {
    let parts = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the path ends with a zero, and `descriptor` is ours to fill in.
    unsafe {
        GetNamedSecurityInfoW(
            &HSTRING::from(path),
            SE_FILE_OBJECT,
            parts,
            None,
            None,
            None,
            None,
            &mut descriptor,
        )
        .ok()?
    };
    let mut text = PWSTR::null();
    // SAFETY: the descriptor was made just now, and `text` is ours to fill in.
    let converted = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            parts,
            &mut text,
            None,
        )
    };
    // SAFETY: when it worked, `text` ends with a zero. Windows made both with `LocalAlloc`, and
    // neither is used after this.
    unsafe {
        let rights = converted.map(|()| String::from_utf16_lossy(text.as_wide()));
        LocalFree(Some(HLOCAL(text.0.cast())));
        LocalFree(Some(HLOCAL(descriptor.0)));
        rights
    }
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;

    use windows::Win32::UI::Shell::FOLDERID_Windows;

    use super::*;

    fn open_folder(path: &Path) -> File {
        let flags = FILE_FLAG_BACKUP_SEMANTICS.0;
        OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(path)
            .unwrap()
    }

    /// An empty folder in the only place where tests may write.
    fn sandbox(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join("klarsyn-sandbox").join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// Asks Windows for the id through a file's only name.
    fn id_of(path: &Path) -> u64 {
        use windows::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let file = open_folder(path);
        let mut found = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the file is open, and `found` is ours to fill in.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut found) }.unwrap();
        u64::from(found.nFileIndexHigh) << 32 | u64::from(found.nFileIndexLow)
    }

    #[test]
    fn finds_all_names_of_a_file_by_its_id() {
        let folder = sandbox("names by id");
        let other = folder.join("Ærø");
        fs::create_dir(&other).unwrap();
        fs::write(folder.join("first.txt"), "12345").unwrap();
        let id = id_of(&folder.join("first.txt"));
        // Enough long names that the first buffer is too small
        for number in 0..40 {
            let name = format!("{number} {}.txt", "å".repeat(200));
            fs::hard_link(folder.join("first.txt"), other.join(name)).unwrap();
        }

        let files = Files::on_the_drive_of(open_folder(&folder));
        let (names, details) = files.names(id).unwrap();
        assert_eq!(names.len(), 41);
        assert!(names.contains(&(id_of(&folder), "first.txt".into())));
        let last = format!("39 {}.txt", "å".repeat(200));
        assert!(names.contains(&(id_of(&other), last)));
        assert_eq!((details.size, details.old), (5, false));
        assert!(details.modified > 1_700_000_000);
        assert_eq!(files.details(id), Some(details));

        let (names, details) = files.names(id_of(&other)).unwrap();
        assert_eq!(names, [(id_of(&folder), "Ærø".into())]);
        assert_eq!(details.attributes & 0x10, 0x10);

        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(files.names(id), None);
    }

    #[test]
    fn a_folder_with_other_rights_is_refused() {
        let folder = sandbox("not locked");
        let refused = make_locked_folder(&folder).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        remove_locked_folder(&folder).unwrap();
        assert!(folder.exists(), "it isn't ours, so it must stay");
        fs::remove_dir(&folder).unwrap();
        remove_locked_folder(&folder).unwrap();
    }

    #[test]
    fn finds_the_drive_that_windows_is_on() {
        let windows = known_folder(&FOLDERID_Windows).unwrap();
        let drive = windows.to_str().unwrap()[..2].to_owned();
        assert!(internal_drives().contains(&drive), "{drive} is missing");
        assert!(!is_usb(&drive).unwrap());
        assert!(is_usb("no drive").is_err());
    }

    #[test]
    fn odd_dates_become_the_nearest_one() {
        assert_eq!([-5, 7, i64::MAX].map(seconds), [0, 7, u32::MAX]);
    }
}
