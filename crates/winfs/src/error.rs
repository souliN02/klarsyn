//! Why something couldn't be done with a file. This is the only place that knows Windows' codes.

use std::io;

use windows::{
    Win32::{
        Foundation::{
            E_ABORT, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BAD_PATHNAME,
            ERROR_CANCELLED, ERROR_DIR_NOT_EMPTY, ERROR_DISK_FULL, ERROR_FILE_EXISTS,
            ERROR_FILE_NOT_FOUND, ERROR_FILENAME_EXCED_RANGE, ERROR_HANDLE_DISK_FULL,
            ERROR_INVALID_NAME, ERROR_LOCK_VIOLATION, ERROR_PATH_NOT_FOUND,
            ERROR_PRIVILEGE_NOT_HELD, ERROR_REQUEST_ABORTED, ERROR_SHARING_VIOLATION,
            ERROR_USER_MAPPED_FILE, ERROR_WRITE_PROTECT, WIN32_ERROR,
        },
        UI::Shell::{
            COPYENGINE_E_ACCESS_DENIED_DEST, COPYENGINE_E_ACCESS_DENIED_SRC,
            COPYENGINE_E_ACCESSDENIED_READONLY, COPYENGINE_E_ALREADY_EXISTS_FOLDER,
            COPYENGINE_E_ALREADY_EXISTS_NORMAL, COPYENGINE_E_ALREADY_EXISTS_READONLY,
            COPYENGINE_E_ALREADY_EXISTS_SYSTEM, COPYENGINE_E_CANCELLED,
            COPYENGINE_E_DEST_SAME_TREE, COPYENGINE_E_DEST_SUBTREE, COPYENGINE_E_DISK_FULL,
            COPYENGINE_E_DISK_FULL_CLEAN, COPYENGINE_E_INVALID_FILES_DEST,
            COPYENGINE_E_INVALID_FILES_SRC, COPYENGINE_E_NEWFILE_NAME_TOO_LONG,
            COPYENGINE_E_NEWFOLDER_NAME_TOO_LONG, COPYENGINE_E_PATH_NOT_FOUND_DEST,
            COPYENGINE_E_PATH_NOT_FOUND_SRC, COPYENGINE_E_PATH_TOO_DEEP_DEST,
            COPYENGINE_E_PATH_TOO_DEEP_SRC, COPYENGINE_E_REMOVABLE_FULL,
            COPYENGINE_E_REQUIRES_ELEVATION, COPYENGINE_E_SHARING_VIOLATION_DEST,
            COPYENGINE_E_SHARING_VIOLATION_SRC, COPYENGINE_E_USER_CANCELLED,
        },
    },
    core::HRESULT,
};

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("another program has it open")]
    InUse,
    #[error("this user may not do that")]
    Forbidden,
    #[error("it isn't there any more")]
    Gone,
    #[error("the drive is full")]
    Full,
    #[error("there is something with that name already")]
    Exists,
    #[error("a folder can't go into itself")]
    IntoItself,
    #[error("Windows doesn't allow this name")]
    BadName,
    /// It isn't the file that somebody has seen, or there is something new in the folder.
    #[error("it was changed in the meantime")]
    Changed,
    #[error("it was stopped")]
    Stopped,
    #[error(transparent)]
    Windows(io::Error),
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        let code = error.raw_os_error().unwrap_or_default();
        match WIN32_ERROR(code as u32) {
            ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_USER_MAPPED_FILE => Self::InUse,
            ERROR_ACCESS_DENIED | ERROR_WRITE_PROTECT | ERROR_PRIVILEGE_NOT_HELD => Self::Forbidden,
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Self::Gone,
            ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL => Self::Full,
            ERROR_FILE_EXISTS | ERROR_ALREADY_EXISTS => Self::Exists,
            ERROR_INVALID_NAME | ERROR_BAD_PATHNAME | ERROR_FILENAME_EXCED_RANGE => Self::BadName,
            ERROR_DIR_NOT_EMPTY => Self::Changed,
            ERROR_REQUEST_ABORTED | ERROR_CANCELLED => Self::Stopped,
            _ => match HRESULT(code) {
                COPYENGINE_E_SHARING_VIOLATION_SRC | COPYENGINE_E_SHARING_VIOLATION_DEST => {
                    Self::InUse
                }
                COPYENGINE_E_ACCESS_DENIED_SRC
                | COPYENGINE_E_ACCESS_DENIED_DEST
                | COPYENGINE_E_ACCESSDENIED_READONLY
                | COPYENGINE_E_REQUIRES_ELEVATION => Self::Forbidden,
                COPYENGINE_E_PATH_NOT_FOUND_SRC | COPYENGINE_E_PATH_NOT_FOUND_DEST => Self::Gone,
                COPYENGINE_E_DISK_FULL
                | COPYENGINE_E_DISK_FULL_CLEAN
                | COPYENGINE_E_REMOVABLE_FULL => Self::Full,
                COPYENGINE_E_ALREADY_EXISTS_NORMAL
                | COPYENGINE_E_ALREADY_EXISTS_READONLY
                | COPYENGINE_E_ALREADY_EXISTS_SYSTEM
                | COPYENGINE_E_ALREADY_EXISTS_FOLDER => Self::Exists,
                COPYENGINE_E_DEST_SUBTREE | COPYENGINE_E_DEST_SAME_TREE => Self::IntoItself,
                COPYENGINE_E_INVALID_FILES_SRC
                | COPYENGINE_E_INVALID_FILES_DEST
                | COPYENGINE_E_PATH_TOO_DEEP_SRC
                | COPYENGINE_E_PATH_TOO_DEEP_DEST
                | COPYENGINE_E_NEWFILE_NAME_TOO_LONG
                | COPYENGINE_E_NEWFOLDER_NAME_TOO_LONG => Self::BadName,
                COPYENGINE_E_USER_CANCELLED | COPYENGINE_E_CANCELLED | E_ABORT => Self::Stopped,
                _ => Self::Windows(error),
            },
        }
    }
}

impl From<windows::core::Error> for FileError {
    fn from(error: windows::core::Error) -> Self {
        io::Error::from(error).into()
    }
}
