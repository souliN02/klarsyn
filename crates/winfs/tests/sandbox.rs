//! Proves that every function that changes files asks the sandbox check first. Only files in a folder
//! of its own in `target` are in danger when that is broken. So nothing here may ever point at a
//! real folder, or at the sandbox itself. Those are tested in `src/sandbox.rs`, on the check alone.
//! Files that were cut are tested in `clipboard.rs`, because that needs a clipboard.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(not(feature = "real-files"))]

#[path = "../src/testing.rs"]
mod testing;

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
};

use klarsyn_winfs::{
    Binned, Contents, FileError, Progress, check_for_bin, copy_files, delete_files, make_file,
    make_folder, move_files, recycle, remove_empty, rename, restore, set_attributes,
};
use testing::*;

struct Try<'a> {
    /// Here is `file.txt`, and a folder `empty`.
    folder: PathBuf,
    /// Another folder with the same, always in the sandbox.
    good: &'a Path,
    binned: &'a Binned,
    bin: &'a RefCell<CleanBin>,
}

type Change = fn(&Try) -> Result<(), FileError>;

/// Every function that changes files, in every direction.
const CHANGES: [(&str, Change); 13] = [
    ("copy to", |t| {
        copied(&t.good.join("file.txt"), &t.folder.join("new"))
    }),
    ("rename", |t| {
        rename(&t.folder.join("file.txt"), &t.folder.join("new")).map(drop)
    }),
    ("make a file", |t| {
        make_file(&t.folder.join("new")).map(drop)
    }),
    ("make a folder", |t| {
        make_folder(&t.folder.join("new")).map(drop)
    }),
    ("hide", |t| set_attributes(&t.folder.join("file.txt"), 2)),
    ("remove", |t| remove_empty(&t.folder.join("empty"))),
    ("delete a file", |t| deleted(&t.folder.join("file.txt"))),
    ("delete a folder", |t| deleted(&t.folder.join("empty"))),
    ("recycle a file", |t| {
        recycled(&t.folder.join("file.txt"), t.bin).map(drop)
    }),
    ("recycle a folder", |t| {
        recycled(&t.folder.join("empty"), t.bin).map(drop)
    }),
    ("restore", |t| {
        restore(vec![(t.binned.clone(), t.folder.join("new"))], &none()).remove(0)
    }),
    ("move to", |t| {
        moved(&t.good.join("file.txt"), &t.folder.join("new"))
    }),
    ("move out of", |t| {
        moved(&t.folder.join("file.txt"), &t.good.join("new"))
    }),
];

fn none() -> Progress {
    Progress::default()
}

fn copied(from: &Path, to: &Path) -> Result<(), FileError> {
    let mut copied = copy_files(&[(from.into(), to.into())], &none());
    copied.remove(0).map(drop)
}

fn moved(from: &Path, to: &Path) -> Result<(), FileError> {
    let mut moved = move_files(&[(from.into(), to.into())], &none());
    moved.remove(0).map(drop)
}

fn deleted(path: &Path) -> Result<(), FileError> {
    delete_files(vec![Contents::of(path, &none())?], &none()).remove(0)
}

fn recycled(path: &Path, bin: &RefCell<CleanBin>) -> Result<Binned, FileError> {
    let fitting = check_for_bin(vec![path.into()], &none()).fitting;
    let binned = recycle(fitting, &none()).remove(0).1?;
    bin.borrow_mut().0.push(binned.place().into());
    Ok(binned)
}

fn fill(folder: &Path) {
    write(&folder.join("file.txt"), "precious");
    fs::create_dir_all(folder.join("empty")).unwrap();
}

/// A new folder in `target`, with files that nobody misses.
fn outside(name: &str) -> Folder {
    let folder = empty(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name));
    fill(&folder);
    fill(&folder.join("sub"));
    folder
}

#[track_caller]
fn is_refused(what: &str, done: Result<(), FileError>) {
    let why = done.expect_err(what).to_string();
    assert!(why.contains("the sandbox"), "{what}: {why}");
}

#[test]
fn only_what_is_in_the_sandbox_can_be_changed() {
    let bin = RefCell::default();
    let inside = sandbox("check");
    let outside = outside("outside the sandbox");
    fill(&inside);
    write(&inside.join("binned.txt"), "binned");
    junction(&inside.join("way out"), &outside);
    let binned = &recycled(&inside.join("binned.txt"), &bin).unwrap();
    let before = (tree(&outside), tree(&inside));

    let link = inside.join("way out");
    for folder in [&*outside, &outside.join("sub"), &link, &link.join("sub")] {
        let place = Try {
            folder: folder.to_owned(),
            good: &inside,
            binned,
            bin: &bin,
        };
        for (name, change) in CHANGES {
            is_refused(name, change(&place));
            let now = (tree(&outside), tree(&inside));
            assert_eq!(now, before, "{name} {folder:?}");
        }
    }

    // All of it works in the sandbox, and there a link can go without what it leads to
    for (name, change) in CHANGES {
        let folder = sandbox("check works");
        let (here, good) = (folder.join("here"), folder.join("good"));
        fill(&here);
        fill(&good);
        let place = Try {
            folder: here,
            good: &good,
            binned,
            bin: &bin,
        };
        change(&place).expect(name);
    }
    deleted(&link).unwrap();
    assert_eq!(tree(&outside), before.0);
}

#[test]
fn a_way_up_and_out_of_the_sandbox_is_refused() {
    let inside = sandbox("check up");
    let outside = outside("up from the sandbox");
    let before = tree(&outside);
    if inside.components().next() != outside.components().next() {
        println!("`..` doesn't lead to another drive, and that is how it is on GitHub's machine");
        return;
    }
    // From the sandbox up to the drive, and then down to the folder in `target`
    let up: PathBuf = inside.components().skip(2).map(|_| "..").collect();
    let down: PathBuf = outside.components().skip(2).collect();
    let folder = inside.join(up).join(down);
    let (file, new) = (folder.join("file.txt"), folder.join("new"));
    assert!(file.is_file());
    is_refused("make a file", make_file(&new).map(drop));
    is_refused("make a folder", make_folder(&new).map(drop));
    is_refused("hide", set_attributes(&file, 2));
    is_refused("remove", remove_empty(&folder.join("empty")));
    is_refused("rename", rename(&file, &new).map(drop));
    is_refused("copy", copied(&outside.join("file.txt"), &new));
    is_refused("move", moved(&file, &inside.join("new")));
    // Whoever wants to delete it doesn't even get a look at it
    assert!(Contents::of(&file, &none()).is_err());
    let checked = check_for_bin(vec![file], &none());
    assert!(checked.fitting.files().next().is_none() && checked.others.is_empty());
    assert_eq!(tree(&outside), before);
}
