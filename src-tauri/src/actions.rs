//! What the window asks for and hears about when files are copied, moved, renamed or deleted.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::commands::Item;

/// What somebody wants to do with files.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    Copy {
        items: Items,
        into: PathBuf,
    },
    Move {
        items: Items,
        into: PathBuf,
    },
    /// Copies or moves what is on the clipboard, whichever it was put there for.
    Paste {
        into: PathBuf,
    },
    /// To the Recycle Bin.
    Recycle {
        items: Items,
    },
    /// For good. A question comes first.
    Delete {
        items: Items,
    },
    Rename {
        path: PathBuf,
        name: String,
    },
    /// With another name when this one is taken.
    NewFolder {
        folder: PathBuf,
        name: String,
    },
    NewFile {
        folder: PathBuf,
        name: String,
    },
    /// Takes back what was done last.
    Undo,
}

/// Which files. The window only knows the rows on the screen, so Rust finds the paths.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Items {
    Rows(Rows),
    Paths(Vec<PathBuf>),
    /// The files that were dropped on the window last.
    Dropped,
}

/// The selected rows of a list.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Rows {
    pub list: u32,
    pub ids: Vec<u32>,
    pub all: Option<AllBut>,
}

/// After Ctrl+A: every row with an id up to this one, except for these.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct AllBut {
    pub until: u32,
    pub except: Vec<u32>,
}

/// An action that is going on, or that has just ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Job {
    pub id: u32,
    pub kind: Kind,
    pub stage: Stage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Copy,
    Move,
    Recycle,
    Delete,
    Rename,
    New,
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Stage {
    /// It looks at what there is to do.
    Looking,
    /// It waits for an answer.
    Asking { question: Question },
    Working {
        done: Amount,
        all: Amount,
        /// The file that it is busy with.
        name: String,
    },
    /// The window hears this once, and then the job is gone.
    Done(Outcome),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Amount {
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Outcome {
    /// Files and folders that are somewhere they weren't before. At most a thousand, because this is
    /// only for the window to select them.
    pub made: Vec<PathBuf>,
    /// The first ones that were left out.
    pub failed: Vec<Failed>,
    /// How many were left out in all.
    pub failures: usize,
    pub was_stopped: bool,
    /// Ctrl+Z takes back what was done.
    pub can_undo: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Failed {
    pub name: String,
    pub reason: Reason,
}

/// Why something wasn't done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Another program has the file open.
    InUse,
    /// This user may not do that, or the drive can only be read.
    Forbidden,
    Gone,
    /// There isn't enough room on the drive.
    Full,
    /// There is a file or folder with that name.
    Exists,
    /// A folder can't go into itself.
    IntoItself,
    /// An action that was started later isn't done yet, so nobody means an older one.
    StillGoing,
    /// Another action in this window isn't done with it yet.
    Busy,
    /// It isn't the file that the question was about, or there is something new in the folder.
    Changed,
    /// It should have moved to another drive, and the original couldn't be deleted.
    OnlyCopied,
    /// What was copied isn't a file on a drive, such as something in a zip file.
    NotOnDisk,
    /// Windows doesn't allow this name.
    BadName,
    /// What Windows says about it, in the language of Windows.
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "about", rename_all = "snake_case")]
pub enum Question {
    /// There is something with this name already.
    SameName {
        new: Item,
        old: Item,
        /// How many more there are like this.
        others: usize,
        /// Not when one of them is a folder and the other one isn't.
        can_replace: bool,
    },
    /// Nobody can bring these back afterwards.
    ForGood {
        all: Amount,
        /// The first ones.
        names: Vec<String>,
        why: ForGood,
    },
    /// Some of these are under the heading "System and app folders".
    SystemFiles { files: usize, names: Vec<String> },
}

/// Why files don't go to the Recycle Bin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum ForGood {
    /// Somebody pressed Shift+Delete.
    Wanted,
    TooLarge,
    /// The path is too long, or Windows can't work with the name.
    BadPath,
    /// This user may not see everything in the folder, so nobody knows whether it fits.
    Unread,
    /// This drive has none, or it was turned off.
    NoBin,
}

/// What to do with the file that a question is about. The other way out is to stop the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Replace,
    KeepBoth,
    Skip,
    /// Yes, to a question that isn't about a name.
    GoOn,
}
