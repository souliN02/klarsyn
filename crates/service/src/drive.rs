//! One drive and its name index: the scan, the change log, and the saved index.

use std::{
    collections::{HashMap, HashSet, hash_map::Entry},
    fmt,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use klarsyn_core::{Details, Full, Index, LoadError, Position, Query, Results, Row};
use ntfs_reader::{
    HistorySize, Journal, JournalOptions, JournalPosition, MftScan, NextUsn, NtfsFile,
    NtfsReaderError, Volume,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

use crate::{
    changes::{Change, apply},
    files::{Files, seconds},
};

/// How often the change log is read.
const WAIT: Duration = Duration::from_millis(250);
/// How much of the change log is read at a time.
const PAGE: usize = 1 << 18;
/// About how much room one change takes in the log.
const CHANGE: u64 = 110;
/// The index is saved again when the log has grown this much. Windows keeps 32 MB of it, so the
/// saved index never gets too old to go on from. A small drive gets a smaller log than that, but
/// reading all of it again takes no time.
const SAVE_AFTER: i64 = 8 << 20;
/// A file that is written all the time isn't asked for its size more often than this.
const DETAILS_LAST: Duration = Duration::from_secs(30);
// shortcut: Windows is on C:, ask Windows for its folders when Klarsyn must run on other setups
const FSUTIL: &str = r"C:\Windows\System32\fsutil.exe";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Reading the drive needs admin rights. Start this with: npm run service:dev")]
    NotAdmin,
    #[error("The drive can't be read: {0}")]
    Drive(NtfsReaderError),
    #[error("Windows couldn't make a change log on {0}")]
    NoLog(String),
    #[error("{0} changes faster than it can be read")]
    TooBusy(String),
    #[error(transparent)]
    Full(#[from] Full),
    #[error(transparent)]
    Load(#[from] LoadError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl From<NtfsReaderError> for Error {
    fn from(error: NtfsReaderError) -> Self {
        match error {
            NtfsReaderError::AccessDenied => Self::NotAdmin,
            other => Self::Drive(other),
        }
    }
}

/// How complete the index is. Every answer says this, so nobody thinks a file is gone while it
/// just isn't in the index yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// How many percent of the drive is read.
    Building(u8),
    /// About how many changes are still to be read.
    CatchingUp(u64),
    UpToDate,
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Building(percent) => write!(
                f,
                "reading the drive, {percent}% done, so some files may be missing"
            ),
            Self::CatchingUp(changes) => write!(f, "catching up on {changes} changes"),
            Self::UpToDate => write!(f, "up to date"),
        }
    }
}

pub struct Drive {
    /// Such as `C:`.
    name: String,
    saved: PathBuf,
    files: Files,
    index: RwLock<Index>,
    state: Mutex<State>,
    /// When the size and date of a file were last read because its row was shown.
    details_read: Mutex<HashMap<u64, Instant>>,
}

impl Drive {
    /// `folder` is where the index is saved.
    pub fn new(name: &str, folder: &Path) -> Result<Self, Error> {
        let volume = File::open(volume_path(name)).map_err(NtfsReaderError::from)?;
        Ok(Self {
            name: name.to_owned(),
            saved: folder.join(format!("names-{}.bin", name.trim_end_matches(':'))),
            files: Files::on_the_drive_of(volume),
            index: RwLock::new(Index::new(name)),
            state: Mutex::new(State::Building(0)),
            details_read: Mutex::default(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn state(&self) -> State {
        *lock(&self.state)
    }

    pub fn index(&self) -> RwLockReadGuard<'_, Index> {
        self.index.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn index_mut(&self) -> RwLockWriteGuard<'_, Index> {
        self.index.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Finds names. A row with an old size or date is read again, and because a new date can
    /// change the order, the search is done again too.
    pub fn search(&self, query: &Query, limit: usize) -> Results {
        for _ in 0..3 {
            let results = self.index().search(query, limit);
            let newer = self.read_old_details(&results.rows);
            if newer.is_empty() {
                return results;
            }
            let mut index = self.index_mut();
            for (row, details) in newer {
                // Unless the file was changed again since the search
                if index.details(row.id) == Some(row.details) {
                    index.set_details(row.id, details);
                }
            }
        }
        self.index().search(query, limit)
    }

    fn read_old_details<'a>(&self, rows: &'a [Row]) -> Vec<(&'a Row, Details)> {
        let mut read = lock(&self.details_read);
        read.retain(|_, when| when.elapsed() < DETAILS_LAST);
        let old = rows.iter().filter(|row| row.details.old);
        let old = old.filter(|row| match read.entry(row.id) {
            Entry::Occupied(_) => false,
            Entry::Vacant(entry) => {
                entry.insert(Instant::now());
                true
            }
        });
        old.filter_map(|row| Some((row, self.files.details(row.id)?)))
            .collect()
    }

    /// Makes the index complete, and gives back the change log from where it goes on.
    pub fn open(&self) -> Result<Journal, Error> {
        match self.go_on() {
            Ok(log) => Ok(log),
            Err(Error::NotAdmin) => Err(Error::NotAdmin),
            // No saved index, or the log no longer reaches back to it
            Err(reason) => {
                println!("Reading all of {}, because: {reason}", self.name);
                self.scan()
            }
        }
    }

    /// Loads the saved index and reads what has changed since.
    pub fn go_on(&self) -> Result<Journal, Error> {
        let start = Instant::now();
        let file = File::open(&self.saved)?;
        let length = file.metadata()?.len();
        let index = Index::load(file, length)?;
        let Position { log, at } = index.position;
        let mut log = self.log(NextUsn::Custom(JournalPosition {
            journal_id: log,
            usn: at,
        }))?;
        println!("Loaded {} names in {:.1?}", index.len(), start.elapsed());
        *self.index_mut() = index;
        self.catch_up(&mut log)?;
        // The saved index never gets far behind this way, also when the computer is never shut
        // down properly
        if log.next_usn() - at > SAVE_AFTER {
            self.try_to_save();
        }
        Ok(log)
    }

    /// Reads the whole file table.
    fn scan(&self) -> Result<Journal, Error> {
        for _ in 0..3 {
            self.set_state(State::Building(0));
            let start = Instant::now();
            let before = self.end_of_log()?;
            *self.index_mut() = Index::new(&self.name);
            let mut scan = MftScan::new(self.volume()?)?;
            let all = scan.record_count().max(1);
            while let Some(chunk) = scan.next_chunk()? {
                let mut index = self.index_mut();
                chunk.files().try_for_each(|file| add(&mut index, &file))?;
                drop(index);
                // Half of the work is done before the first files come
                let percent = 50 + chunk.records().end * 50 / all;
                self.set_state(State::Building(percent as u8));
            }
            let unreadable = scan.corrupt_records();
            drop(scan);
            let names = self.index().len();
            println!(
                "Read {names} names in {:.1?}, {unreadable} unreadable",
                start.elapsed()
            );

            // Windows writes the file table to the disk some seconds late, and the scan reads the
            // disk. So the log is read from its oldest change and not from where the scan began.
            let mut log = self.log(NextUsn::First)?;
            if log.journal_id() != before.journal_id || log.first_usn() > before.usn {
                continue; // so much changed during the scan that the log lost some of it
            }
            match self.catch_up(&mut log) {
                Err(Error::Drive(NtfsReaderError::JournalEntryDeleted)) => continue,
                result => result?,
            }
            self.try_to_save();
            return Ok(log);
        }
        Err(Error::TooBusy(self.name.clone()))
    }

    /// Puts everything in the index that is in the change log by now.
    pub fn catch_up(&self, log: &mut Journal) -> Result<(), Error> {
        let start = Instant::now();
        let mut changes = 0;
        loop {
            let page = log.read_sized(PAGE)?;
            let position = Position {
                log: log.journal_id(),
                at: log.next_usn(),
            };
            if page.caught_up {
                // An empty log has a position too
                if self.index().position != position {
                    self.index_mut().position = position;
                }
                self.set_state(State::UpToDate);
                if changes > 10_000 {
                    println!("Read {changes} changes in {:.1?}", start.elapsed());
                }
                return Ok(());
            }
            changes += page.records.len();
            let behind = self.behind(log, page.records.len())?;
            if behind > 0 {
                self.set_state(State::CatchingUp(behind));
            }

            let mut unclear = HashSet::new();
            let mut index = self.index_mut();
            for record in &page.records {
                let ids = (
                    record.file_id.as_reference(),
                    record.parent_id.as_reference(),
                );
                let (Some(id), Some(parent)) = ids else {
                    continue;
                };
                let change = Change {
                    id,
                    parent,
                    name: &record.name.to_string_lossy(),
                    reason: record.reason,
                    attributes: record.file_attributes,
                    time: seconds(record.timestamp.unix_timestamp()),
                };
                if apply(&mut index, &change)? {
                    unclear.insert(id);
                }
            }
            index.position = position;
            drop(index);

            // Without the lock, because this can take a while and searches must go on
            for id in unclear {
                if let Some((names, details)) = self.files.names(id) {
                    self.index_mut().set_names(id, &names, details)?;
                }
            }
        }
    }

    /// Keeps the index right until `stop` is set, and then saves it.
    pub fn follow(&self, log: &mut Journal, stop: &AtomicBool) -> Result<(), Error> {
        let mut saved = log.next_usn();
        while !stop.load(Relaxed) {
            if let Err(error) = self.catch_up(log) {
                println!("Reading all of {} again, because: {error}", self.name);
                *log = self.scan()?;
                saved = log.next_usn();
            } else if log.next_usn() - saved > SAVE_AFTER {
                self.try_to_save();
                saved = log.next_usn();
            }
            thread::sleep(WAIT);
        }
        self.save()
    }

    /// Writes a new file beside the old one, so there is always a whole one.
    pub fn save(&self) -> Result<(), Error> {
        let start = Instant::now();
        let new = self.saved.with_extension("new");
        let mut file = File::create(&new)?;
        self.index().save(&mut file)?;
        // Also makes sure that every change in this index is in the log on the disk. Otherwise the
        // log could go on from an earlier place after a power cut, and those changes would be lost.
        file.sync_all()?;
        let megabytes = file.metadata()?.len() >> 20;
        drop(file);
        fs::rename(&new, &self.saved)?;
        println!("Saved {megabytes} MB in {:.1?}", start.elapsed());
        Ok(())
    }

    /// Without a saved index everything still works. Only the next start takes longer.
    fn try_to_save(&self) {
        if let Err(error) = self.save() {
            println!("The index couldn't be saved: {error}");
        }
    }

    fn set_state(&self, state: State) {
        *lock(&self.state) = state;
    }

    fn volume(&self) -> Result<Volume, Error> {
        Ok(Volume::new(volume_path(&self.name))?)
    }

    fn log(&self, next_usn: NextUsn) -> Result<Journal, Error> {
        let max_history_size = HistorySize::Limited(0); // old names aren't needed
        let options = JournalOptions {
            next_usn,
            max_history_size,
            ..JournalOptions::default()
        };
        Ok(Journal::new(self.volume()?, options)?)
    }

    /// Where the next change will be in the log. Makes a log if the drive has none.
    fn end_of_log(&self) -> Result<JournalPosition, Error> {
        loop {
            match self.log(NextUsn::Next) {
                Err(Error::Drive(NtfsReaderError::JournalNotActive)) => break,
                // Another program threw the log away, and Windows is still busy with that
                Err(Error::Drive(NtfsReaderError::JournalDeleteInProgress)) => thread::sleep(WAIT),
                log => return Ok(log?.position()),
            }
        }
        // A new log knows nothing from before, so all of that must be on the disk for the scan
        let make = [
            "usn",
            "createjournal",
            "m=67108864",
            "a=8388608",
            &self.name,
        ];
        for arguments in [&make[..], &["volume", "flush", &self.name]] {
            let done = Command::new(FSUTIL)
                .args(arguments)
                .stdout(Stdio::null())
                .status()?;
            if !done.success() {
                return Err(Error::NoLog(self.name.clone()));
            }
        }
        Ok(self.log(NextUsn::Next)?.position())
    }

    /// About how many changes are left, or 0 when this page was the last one.
    fn behind(&self, log: &Journal, in_this_page: usize) -> Result<u64, Error> {
        if in_this_page < PAGE / 1000 {
            return Ok(0);
        }
        let end = self.log(NextUsn::Next)?.next_usn();
        Ok((end - log.next_usn()).max(0) as u64 / CHANGE)
    }
}

/// With a slash at the end, or as plain `C:`, Windows says "Access is denied" even to an admin.
fn volume_path(name: &str) -> String {
    format!(r"\\.\{name}")
}

/// A crash while a lock is held can't happen in release builds, because there it ends the program.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Adds every name of a file in the file table.
fn add(index: &mut Index, file: &NtfsFile) -> Result<(), Full> {
    let Some(id) = file.file_id().as_reference() else {
        return Ok(());
    };
    let info = file.standard_information();
    let content = file.data_streams().find(|stream| stream.name.is_none());
    let folder = if file.is_directory() {
        FILE_ATTRIBUTE_DIRECTORY.0
    } else {
        0
    };
    let details = Details {
        size: content.map_or(0, |content| content.size),
        modified: info.map_or(0, |info| seconds(info.modified().unix_timestamp())),
        attributes: info.map_or(0, |info| info.file_attributes()) | folder,
        old: false,
    };
    file.hard_links()
        .try_for_each(|name| index.add(id, name.parent_reference(), &name.to_string(), details))
}
