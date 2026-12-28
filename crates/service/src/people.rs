//! Who is asking, and which folders belong to somebody else. File names are private too.

use std::os::windows::io::AsRawHandle;

use klarsyn_core::fold_name;
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, RevertToSelf, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        System::{
            Pipes::ImpersonateNamedPipeClient,
            Registry::{
                HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegEnumKeyExW, RegGetValueW,
                RegOpenKeyExW,
            },
            Threading::{GetCurrentThread, OpenThreadToken},
        },
    },
    core::{Owned, PCWSTR, PWSTR, w},
};

/// A person who has signed in on this computer at some time.
#[derive(Clone, Debug)]
pub struct Profile {
    /// Windows' own number for a user. Names can change, this can't.
    pub sid: String,
    pub folder: String,
}

/// The user at the other end of a pipe. Windows says it, so nobody can pretend to be another one.
/// Something must have been read from the pipe before this.
pub fn who_is_asking(pipe: &impl AsRawHandle) -> windows::core::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: the pipe is open, and `token` is ours to fill in.
    let opened = unsafe {
        ImpersonateNamedPipeClient(HANDLE(pipe.as_raw_handle()))?;
        // `true` asks with the rights of the service, not with those of the user
        OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token)
    };
    // SAFETY: the call takes nothing.
    if unsafe { RevertToSelf() }.is_err() {
        // Windows' own advice, because everything after this would be done as somebody else
        std::process::abort();
    }
    opened?;
    // SAFETY: the token was opened just now, and only this owner closes it.
    let token = unsafe { Owned::new(token) };

    let mut buffer = [0_u64; 32]; // the longest SID is 68 bytes
    let size = size_of_val(&buffer) as u32;
    let mut text = PWSTR::null();
    // SAFETY: the buffer has room for the user and is aligned for it, and the SID in it points into
    // the same buffer. Windows made the text, and it is given back right after it was copied.
    unsafe {
        let user = buffer.as_mut_ptr().cast();
        GetTokenInformation(*token, TokenUser, Some(user), size, &mut 0)?;
        ConvertSidToStringSidW((*user.cast::<TOKEN_USER>()).User.Sid, &mut text)?;
        let sid = String::from_utf16_lossy(text.as_wide());
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(sid)
    }
}

/// Everybody who has a profile folder on this computer.
pub fn profiles() -> windows::core::Result<Vec<Profile>> {
    let list = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList");
    let mut key = HKEY::default();
    // SAFETY: the path ends with a zero, and `key` is ours to fill in.
    unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, list, None, KEY_READ, &mut key).ok()? };
    // SAFETY: the key was opened just now, and only this owner closes it.
    let key = unsafe { Owned::new(key) };

    let mut profiles = Vec::new();
    for number in 0.. {
        let mut sid = [0_u16; 256]; // no key has a longer name
        let mut length = sid.len() as u32;
        let name = Some(PWSTR(sid.as_mut_ptr()));
        // SAFETY: `length` says how much room there is in `sid`, which ends with a zero afterwards.
        let found =
            unsafe { RegEnumKeyExW(*key, number, name, &mut length, None, None, None, None) };
        if found == ERROR_NO_MORE_ITEMS {
            break;
        }
        found.ok()?;

        let mut folder = [0_u16; 1024];
        let mut bytes = size_of_val(&folder) as u32;
        // SAFETY: `bytes` says how much room there is in `folder`, and both names end with a zero.
        let read = unsafe {
            RegGetValueW(
                *key,
                PCWSTR(sid.as_ptr()),
                w!("ProfileImagePath"),
                RRF_RT_REG_SZ,
                None,
                Some(folder.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if read == ERROR_FILE_NOT_FOUND {
            continue; // a profile without a folder has nothing to hide
        }
        read.ok()?;
        let sid = String::from_utf16_lossy(&sid[..length as usize]);
        let folder = String::from_utf16_lossy(&folder);
        profiles.push(Profile {
            // When Windows can't load a profile, it puts the real one aside with this at the end
            sid: sid.trim_end_matches(".bak").into(),
            folder: folder.trim_end_matches(['\0', '\\']).into(),
        });
    }
    Ok(profiles)
}

/// What nobody but its owner may find: other people's profile folders, and their part of the
/// Recycle Bin on every drive, where the files in deleted folders keep their names.
pub fn hidden_from(sid: &str, profiles: &[Profile]) -> Vec<String> {
    let own = |folder: &str| {
        let mut mine = profiles.iter().filter(|profile| profile.sid == sid);
        mine.any(|profile| fold_name(&profile.folder) == fold_name(folder))
    };
    // The others are Windows itself and its services
    let is_person = |sid: &str| sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-");
    let others = profiles.iter().filter(|profile| profile.sid != sid);
    others
        .filter(|profile| is_person(&profile.sid) && !own(&profile.folder))
        .flat_map(|Profile { sid, folder }| [folder.clone(), format!(r"$Recycle.Bin\{sid}")])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_profile_of_whoever_runs_this() {
        let own = std::env::var("USERPROFILE").unwrap();
        let profiles = profiles().unwrap();
        assert!(
            profiles
                .iter()
                .any(|profile| profile.folder.eq_ignore_ascii_case(&own)),
            "{own} isn't in {profiles:?}"
        );
    }

    #[test]
    fn everything_of_other_people_is_hidden_and_nothing_else() {
        let profile = |sid: &str, folder: &str| Profile {
            sid: sid.into(),
            folder: folder.into(),
        };
        let profiles = [
            profile("S-1-5-18", r"C:\Windows\system32\config\systemprofile"),
            profile("S-1-5-19", r"C:\Windows\ServiceProfiles\LocalService"),
            profile("S-1-5-21-7-1001", r"C:\Users\TEMP"),
            profile("S-1-5-21-7-1001", r"C:\Users\Bekir"), // was put aside
            profile("S-1-5-21-7-1002", r"D:\People\Anna"),
            profile("S-1-12-1-5-6", r"C:\Users\Work"),
            // An older account of the same person can share the folder
            profile("S-1-5-21-3-1001", r"C:\USERS\bekir"),
        ];
        let anna = [r"D:\People\Anna", r"$Recycle.Bin\S-1-5-21-7-1002"];
        let work = [r"C:\Users\Work", r"$Recycle.Bin\S-1-12-1-5-6"];
        assert_eq!(
            hidden_from("S-1-5-21-7-1001", &profiles),
            [anna, work].concat()
        );
        // Somebody who never signed in here sees nothing of anybody
        assert_eq!(hidden_from("S-1-5-21-9-9", &profiles).len(), 10);
    }
}
