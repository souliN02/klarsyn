//! The trust test on a small virtual drive, with thousands of random changes. It needs admin
//! rights, so only CI runs it: `cargo test -p klarsyn-service -- --ignored --nocapture`

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use klarsyn_core::{Details, Query, ROOT};
use ntfs_reader::Journal;

use crate::{
    audit::audit,
    drive::{Drive, State},
    files::{make_locked_folder, see_every_folder},
};

const SYSTEM: &str = r"C:\Windows\System32";

struct VirtualDrive {
    /// Such as `V:`.
    name: String,
    sandbox: PathBuf,
}

impl VirtualDrive {
    /// It says it has 100 GB, because Windows gives a small drive a very small change log. The
    /// file for it only grows as large as what is really on it.
    fn new() -> Self {
        let sandbox = std::env::temp_dir()
            .join("klarsyn-sandbox")
            .join("virtual drive");
        fs::create_dir_all(&sandbox).unwrap();
        let free = ('F'..='Z')
            .rev()
            .find(|letter| !fs::exists(format!("{letter}:\\")).unwrap());
        let drive = Self {
            name: format!("{}:", free.unwrap()),
            sandbox,
        };
        worked(drive.diskpart(&[
            &format!(
                "create vdisk file=\"{}\" maximum=100000 type=expandable",
                drive.file()
            ),
            &format!("select vdisk file=\"{}\"", drive.file()),
            "attach vdisk",
            "create partition primary",
            "format fs=ntfs label=klarsyn quick",
            &format!("assign letter={}", drive.name),
        ]));
        // Short names such as PROGRA~1 are names too, and must not count as files of their own
        worked(system(
            "fsutil.exe",
            &["8dot3name", "set", &drive.name, "0"],
        ));
        drive
    }

    fn file(&self) -> String {
        self.sandbox.join("drive.vhdx").display().to_string()
    }

    fn diskpart(&self, lines: &[&str]) -> Output {
        let script = self.sandbox.join("diskpart.txt");
        fs::write(&script, lines.join("\r\n")).unwrap();
        system("diskpart.exe", &["/s", &script.display().to_string()])
    }
}

impl Drop for VirtualDrive {
    fn drop(&mut self) {
        self.diskpart(&[
            &format!("select vdisk file=\"{}\"", self.file()),
            "detach vdisk",
        ]);
        let _ = fs::remove_dir_all(&self.sandbox);
    }
}

fn system(program: &str, arguments: &[&str]) -> Output {
    Command::new(Path::new(SYSTEM).join(program))
        .args(arguments)
        .output()
        .unwrap()
}

#[track_caller]
fn worked(done: Output) {
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stdout)
    );
}

/// Random files and folders, changed in every way a program can.
struct Mess {
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
    /// Deleted, but still in use. Windows keeps these under another name until they are closed.
    in_use: Vec<File>,
    seed: u64,
}

impl Mess {
    /// Starts with some folders and files, all in `root`.
    fn new(root: PathBuf) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64;
        let seed = std::env::var("KLARSYN_SEED").map_or(now, |seed| seed.parse().unwrap()) | 1;
        println!("To get the same changes again: KLARSYN_SEED={seed}");
        // Half of an emoji. Windows allows it, although it isn't text
        let broken = OsString::from_wide(&[0x61, 0xD83D, 0x62]);
        fs::write(root.join(broken), "").unwrap();
        let mut mess = Self {
            folders: vec![root],
            files: Vec::new(),
            in_use: Vec::new(),
            seed,
        };
        (0..300).for_each(|_| mess.make_folder());
        (0..3_000).for_each(|_| mess.write());
        mess
    }

    fn make_folder(&mut self) {
        let path = self.new_path();
        if fs::create_dir(&path).is_ok() {
            self.folders.push(path);
        }
    }

    fn below(&mut self, limit: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 8) as usize % limit
    }

    fn any(&mut self, list: fn(&Self) -> &Vec<PathBuf>) -> PathBuf {
        let at = self.below(list(self).len());
        list(self)[at].clone()
    }

    /// Few enough names that they are used again and files are replaced.
    fn new_path(&mut self) -> PathBuf {
        let words = [
            "a",
            "A",
            "Køkken",
            "køkken",
            "A\u{30a}rhus",
            "Århus",
            "日本",
            "😀",
            "long name",
        ];
        let word = words[self.below(words.len())];
        let word = if self.below(50) == 0 {
            word.repeat(200 / word.len())
        } else {
            word.into()
        };
        let end = ["", ".txt", ".PDF", ".tar.gz"][self.below(4)];
        let number = self.below(400);
        self.any(|mess| &mess.folders)
            .join(format!("{word} {number}{end}"))
    }

    /// Some of these can't be done, such as moving a folder into itself. Then nothing changes.
    fn change(&mut self) {
        if self.files.is_empty() {
            return self.write();
        }
        match self.below(100) {
            0..32 => self.write(),
            32..40 => self.make_folder(),
            40..62 => {
                let (from, to) = (self.any(|mess| &mess.files), self.new_path());
                self.rename(&from, &to);
            }
            62..70 => {
                let (from, to) = (self.any(|mess| &mess.folders), self.new_path());
                self.rename(&from, &to);
            }
            70..78 => {
                let (from, to) = (self.any(|mess| &mess.files), self.new_path());
                if fs::hard_link(&from, &to).is_ok() {
                    self.files.push(to);
                }
            }
            78..95 => {
                let path = self.any(|mess| &mess.files);
                if self.below(4) == 0 {
                    self.in_use.extend(File::open(&path));
                }
                if fs::remove_file(&path).is_ok() {
                    self.files.retain(|file| *file != path);
                }
            }
            // Rare, because it takes everything in the folder along
            95 if self.below(4) == 0 => {
                let path = self.any(|mess| &mess.folders);
                if path != self.folders[0] && fs::remove_dir_all(&path).is_ok() {
                    self.files.retain(|file| !file.starts_with(&path));
                    self.folders.retain(|folder| !folder.starts_with(&path));
                }
            }
            _ => self.in_use.clear(),
        }
    }

    fn write(&mut self) {
        let path = if self.below(4) > 0 || self.files.is_empty() {
            self.new_path()
        } else {
            self.any(|mess| &mess.files)
        };
        let file = OpenOptions::new().create(true).append(true).open(&path);
        if file.is_ok_and(|mut file| file.write_all(b"some more text").is_ok())
            && !self.files.contains(&path)
        {
            self.files.push(path);
        }
    }

    fn rename(&mut self, from: &Path, to: &Path) {
        if from == self.folders[0] || fs::rename(from, to).is_err() {
            return;
        }
        self.files.retain(|file| file != to || file == from); // it was replaced
        for path in self.files.iter_mut().chain(&mut self.folders) {
            if let Ok(rest) = path.strip_prefix(from) {
                *path = if rest.as_os_str().is_empty() {
                    to.into()
                } else {
                    to.join(rest)
                };
            }
        }
    }
}

/// Sets the flag at the end of its scope, also when the test fails there. Otherwise the thread that
/// waits for the flag would keep the test running forever.
struct StopAtEnd<'a>(&'a AtomicBool);

impl Drop for StopAtEnd<'_> {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

#[track_caller]
fn passes(drive: &Drive, log: &mut Journal) {
    drive.catch_up(log).unwrap();
    assert_eq!(drive.state(), State::UpToDate);
    let report = audit(drive, log).unwrap();
    assert!(report.passed(), "{report:#?}");
    assert!(report.names > 1_000, "only {} names", report.names);
    println!(
        "Passed with {} names, {} looked at again",
        report.names, report.looked_at_again
    );
}

#[test]
#[ignore = "makes a virtual drive, which needs admin rights"]
fn the_index_of_a_busy_drive_is_complete() {
    let virtual_drive = VirtualDrive::new();
    let name = &virtual_drive.name;
    let saved = virtual_drive.sandbox.join("saved");
    make_locked_folder(&saved).unwrap();
    make_locked_folder(&saved).unwrap(); // the second time it is already there
    see_every_folder().unwrap();
    let mut mess = Mess::new(PathBuf::from(format!(r"\\?\{name}\")));

    let scan = |folder: &str| {
        let folder = virtual_drive.sandbox.join(folder);
        fs::create_dir(&folder).unwrap();
        let drive = Drive::new(name, &folder).unwrap();
        let log = drive.open().unwrap();
        (drive, log)
    };

    println!("-- A drive without a change log");
    let drive = Drive::new(name, &saved).unwrap();
    let mut log = drive.open().unwrap();
    passes(&drive, &mut log);

    println!("-- Files made just before a scan");
    (0..1_000).for_each(|_| mess.write());
    let (late, mut late_log) = scan("late");
    println!("Together with the log it is {} names", late.index().len());
    passes(&late, &mut late_log);

    println!("-- 10,000 changes while the log is followed, with new scans in the middle of them");
    let mut scanned = Vec::new();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let stop_at_end = StopAtEnd(&stop);
        let follower = scope.spawn(|| drive.follow(&mut log, &stop));
        let changes = scope.spawn(|| (0..10_000).for_each(|_| mess.change()));
        while !changes.is_finished() {
            drive.search(&Query::parse("a"), 50);
            if scanned.len() < 5 {
                scanned.push(scan(&format!("scan {}", scanned.len())));
            }
        }
        drop(stop_at_end);
        follower.join().unwrap().unwrap();
    });
    passes(&drive, &mut log);
    scanned
        .iter_mut()
        .for_each(|(drive, log)| passes(drive, log));

    println!("-- A restart, with changes while it was off");
    drop((drive, log));
    (0..2_000).for_each(|_| mess.change());
    let drive = Drive::new(name, &saved).unwrap();
    let mut log = drive.go_on().unwrap();
    passes(&drive, &mut log);

    println!("-- The log is thrown away while it is followed");
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let stop_at_end = StopAtEnd(&stop);
        let follower = scope.spawn(|| drive.follow(&mut log, &stop));
        (0..300).for_each(|_| mess.change());
        worked(system("fsutil.exe", &["usn", "deletejournal", "/d", name]));
        (0..300).for_each(|_| mess.change());
        thread::sleep(Duration::from_secs(2));
        drop(stop_at_end);
        follower.join().unwrap().unwrap();
    });
    passes(&drive, &mut log);

    println!("-- The log was thrown away before a restart, so the saved index can't be used");
    drop((drive, log));
    worked(system("fsutil.exe", &["usn", "deletejournal", "/d", name]));
    (0..500).for_each(|_| mess.change());
    let drive = Drive::new(name, &saved).unwrap();
    assert!(drive.go_on().is_err());
    let mut log = drive.open().unwrap();
    passes(&drive, &mut log);

    println!("-- Sizes are read again when a row is shown");
    let path = mess.folders[0].join("size.txt");
    for size in [3, 5] {
        fs::write(&path, vec![b'x'; size]).unwrap();
        drive.catch_up(&mut log).unwrap();
        // The second time it was read a moment ago, so it stays marked as old
        let rows = drive.search(&Query::parse("size.txt"), 9).rows;
        assert_eq!((rows[0].details.size, rows[0].details.old), (3, size == 5));
    }

    println!("-- The test itself notices what is wrong");
    let mut index = drive.index_mut();
    let lost = index
        .names()
        .find(|name| name.name == "size.txt")
        .unwrap()
        .id;
    let twice = index
        .names()
        .find(|name| name.parent == ROOT && !name.is_folder);
    let twice = twice.unwrap().name.to_owned();
    index.remove(lost);
    index
        .add(7 << 48 | 900_000, ROOT, "not there.txt", Details::default())
        .unwrap();
    index
        .add(7 << 48 | 900_001, ROOT, &twice, Details::default())
        .unwrap();
    drop(index);
    let mut report = audit(&drive, &mut log).unwrap();
    report.extra.sort();
    let mut extra = [format!("{name}\\not there.txt"), format!("{name}\\{twice}")];
    extra.sort();
    assert_eq!(report.missing, [format!("{name}\\size.txt")]);
    assert_eq!(report.extra, extra);
    assert!(!report.passed());
}

/// Temporary: does a bare scan see what happened just before it?
#[test]
#[ignore = "experiment"]
fn experiment() {
    use std::collections::HashSet;
    let virtual_drive = VirtualDrive::new();
    let name = &virtual_drive.name;
    see_every_folder().unwrap();
    let mut mess = Mess::new(PathBuf::from(format!(r"\\?\{name}\")));
    let drive = Drive::new(name, &virtual_drive.sandbox).unwrap();
    let mut log = drive.open().unwrap();
    for held in [false, true] {
        // A volume that is opened before the changes, or after them
        let mut before = Some(ntfs_reader::Volume::new(format!(r"\\.\{name}")).unwrap());
        for round in 0..10 {
            (0..300).for_each(|_| mess.change());
            let volume = match before.take() {
                Some(volume) if held => volume,
                _ => ntfs_reader::Volume::new(format!(r"\\.\{name}")).unwrap(),
            };
            let mut scan = ntfs_reader::MftScan::new(volume).unwrap();
            let mut bare = HashSet::new();
            while let Some(chunk) = scan.next_chunk().unwrap() {
                for file in chunk.files() {
                    let id = file.file_id().as_reference().unwrap();
                    for link in file.hard_links() {
                        bare.insert((id, link.parent_reference(), link.to_string()));
                    }
                }
            }
            let unreadable = scan.corrupt_records();
            drive.catch_up(&mut log).unwrap();
            let index = drive.index();
            let truth: HashSet<_> = index
                .names()
                .map(|n| (n.id, n.parent, n.name.to_owned()))
                .collect();
            println!(
                "EXPERIMENT held {held} round {round}: {} names, bare scan missed {}, had {} too many, {unreadable} unreadable",
                truth.len(),
                truth.difference(&bare).count(),
                bare.difference(&truth).count()
            );
        }
    }
}
