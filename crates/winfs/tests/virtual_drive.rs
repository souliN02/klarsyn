//! Moving to another drive, and a drive that is full. That takes a small virtual drive, which needs
//! admin rights, so only GitHub's machine runs this: `cargo test -p klarsyn-winfs -- --ignored`
#![allow(clippy::unwrap_used)]

#[path = "../src/testing.rs"]
mod testing;

use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
};

use klarsyn_winfs::{FileError, LeftOut, Progress, copy_files, is_same_drive, measure, move_files};
use testing::*;

/// A drive of 64 MB without a letter. It is a folder in the sandbox.
struct VirtualDrive {
    /// Everything of this test.
    sandbox: PathBuf,
}

impl VirtualDrive {
    /// `diskpart` takes a path up to the first space, so there can't be one in `sandbox`.
    fn new(sandbox: PathBuf) -> Self {
        let drive = Self { sandbox };
        fs::create_dir(drive.folder()).unwrap();
        let (file, folder) = (drive.file(), drive.folder());
        let (file, folder) = (file.display(), folder.display());
        drive.diskpart(&[
            &format!("create vdisk file={file} maximum=64 type=expandable"),
            &format!("select vdisk file={file}"),
            "attach vdisk",
            "create partition primary",
            "format fs=ntfs label=klarsyn quick",
            &format!("assign mount={folder}"),
        ]);
        drive
    }

    fn file(&self) -> PathBuf {
        self.sandbox.join("drive.vhdx")
    }

    /// Where the files of the drive are.
    fn folder(&self) -> PathBuf {
        self.sandbox.join("drive")
    }

    fn diskpart(&self, lines: &[&str]) {
        let script = self.sandbox.join("diskpart.txt");
        fs::write(&script, lines.join("\r\n")).unwrap();
        let program = r"C:\Windows\System32\diskpart.exe";
        let done = Command::new(program)
            .arg("/s")
            .arg(script)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&done.stdout);
        // Not an `assert`, because this also runs at the end of a test that has failed
        if !done.status.success() {
            println!("{said}");
        }
    }
}

impl Drop for VirtualDrive {
    fn drop(&mut self) {
        let select = format!("select vdisk file={}", self.file().display());
        self.diskpart(&[&select, "detach vdisk"]);
    }
}

fn move_one(from: &Path, to: &Path, progress: &Progress) -> Result<Vec<LeftOut>, FileError> {
    let moved = move_files(&[(from.into(), to.into())], progress).remove(0)?;
    assert_eq!(moved.to, to);
    Ok(moved.left_out)
}

#[test]
#[ignore = "makes a virtual drive, which needs admin rights"]
fn files_are_safe_on_their_way_to_another_drive() {
    let sandbox = sandbox("virtual-drive-of-files");
    let virtual_drive = VirtualDrive::new(long_name(&sandbox));
    let (here, there) = (sandbox.join("here"), virtual_drive.folder());
    fs::create_dir(&here).unwrap();
    assert!(!is_same_drive(&here, &there), "the drive isn't there");
    let none = Progress::default();

    println!("-- A folder with everything odd in it");
    let (folder, outside) = (here.join("folder"), here.join("outside"));
    for name in ["a.txt", "nul", "dot.", "web"] {
        write(&folder.join(name), name);
    }
    write(&folder.join("web:Zone.Identifier"), "ZoneId=3");
    write(&folder.join("x".repeat(150)).join("y".repeat(150)), "deep");
    write(&outside.join("keep.txt"), "keep");
    junction(&folder.join("link"), &outside);
    attrib(&folder.join("a.txt"), &["+r", "+h"]);
    let (before, beside) = (tree(&folder), tree(&outside));
    let all = measure(&folder, &none);
    let progress = Progress::default();
    let left_out = move_one(&folder, &there.join("folder"), &progress).unwrap();
    assert!(left_out.is_empty(), "{left_out:?}");
    assert!(!is_there(&folder));
    assert_eq!(tree(&there.join("folder")), before);
    assert_eq!(
        read(&there.join("folder").join("web:Zone.Identifier")),
        "ZoneId=3"
    );
    assert_eq!(tree(&outside), beside);
    assert_eq!(progress.done(), (all.files, all.bytes));

    println!("-- And back, while somebody reads one of the files");
    let held = hold(&there.join("folder").join("web"));
    let left_out = move_one(&there.join("folder"), &folder, &none).unwrap();
    assert!(
        matches!(
            &left_out[..],
            [LeftOut {
                why: FileError::InUse,
                ..
            }]
        ),
        "{left_out:?}"
    );
    assert_eq!(left_out[0].path, there.join("folder").join("web"));
    assert_eq!(tree(&there.join("folder")), before);
    drop(held);

    println!("-- A file that is larger than the drive");
    let (large, small) = (
        here.join("large").join("large.bin"),
        here.join("large").join("a.txt"),
    );
    write(&small, "small");
    File::create(&large).unwrap().set_len(100 << 20).unwrap();
    let copied = copy_files(&[(large.clone(), there.join("large.bin"))], &none).remove(0);
    for done in [
        copied.map(|copied| copied.left_out),
        move_one(&large, &there.join("large.bin"), &none),
    ] {
        assert!(matches!(done, Err(FileError::Full)), "{done:?}");
        assert!(!is_there(&there.join("large.bin")));
        assert_eq!(fs::metadata(&large).unwrap().len(), 100 << 20);
    }

    println!("-- The same file in a folder");
    let left_out = move_one(&here.join("large"), &there.join("large"), &none).unwrap();
    assert!(
        matches!(
            &left_out[..],
            [LeftOut {
                why: FileError::Full,
                ..
            }]
        ),
        "{left_out:?}"
    );
    assert!(!is_there(&there.join("large").join("large.bin")));
    assert_eq!(read(&there.join("large").join("a.txt")), "small");
    assert!(is_there(&small) && is_there(&large));
}
