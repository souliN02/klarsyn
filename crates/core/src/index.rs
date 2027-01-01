//! Every name on one drive, kept in memory so that a search never touches the disk.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};

use crate::fold::{ascii_spellings, fold_name};

/// The file id of the top folder, the same on every NTFS drive.
pub const ROOT: u64 = 5 << 48 | 5;
/// The top folder is the first entry, so every path ends there.
const TOP: usize = 0;

const FOLDER: u32 = 0x10; // FILE_ATTRIBUTE_DIRECTORY
/// Windows doesn't use this attribute. Here it says that the size and date must be read again.
const OLD_DETAILS: u32 = 1 << 31;

/// NTFS keeps this id for its own file table, so it can mark entries that are gone.
pub(crate) const GONE: u64 = 0;
const NONE: u32 = u32::MAX;
/// A Windows path has at most 32,767 characters. More folders than this can only be a loop, which
/// can exist for a moment while old changes are read again.
const DEEPEST: usize = 1 << 14;

const SYSTEM_FOLDERS_AT_THE_TOP: [&str; 5] = [
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "$recycle.bin",
];
const SYSTEM_FOLDERS: [&str; 4] = ["appdata", "node_modules", ".git", "target"];

/// Whether Windows or some program keeps its own files there. This is for a full path, so a name on
/// its own never is. Of a file only the folders count, and not its own name.
pub fn is_in_system_folder(path: &str, is_folder: bool) -> bool {
    let folder = match path.rsplit_once('\\') {
        Some((above, _)) if !is_folder => above,
        _ => path,
    };
    let folded = fold_name(folder);
    let mut folders = folded.split('\\').skip(1).enumerate();
    folders.any(|(depth, name)| is_system_folder(name, depth == 0))
}

fn is_system_folder(name: &str, at_the_top: bool) -> bool {
    SYSTEM_FOLDERS.contains(&name) || at_the_top && SYSTEM_FOLDERS_AT_THE_TOP.contains(&name)
}

#[derive(Debug, thiserror::Error)]
#[error("This drive has more names than the index can hold")]
pub struct Full;

/// What is known about a file besides its names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Details {
    pub size: u64,
    /// Seconds since 1970. Good until 2106, and half the size of Windows' own date.
    pub modified: u32,
    /// Windows' `FILE_ATTRIBUTE_*` flags. The one for a folder must be set.
    pub attributes: u32,
    /// The size and date have changed since they were read.
    pub old: bool,
}

/// How far the drive's change log has been read into the index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub log: u64,
    pub at: i64,
}

/// One name in the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name<'a> {
    pub id: u64,
    pub parent: u64,
    pub name: &'a str,
    pub is_folder: bool,
}

/// One entry per name, so a file with several names has several entries. An entry is a position in
/// the arrays below. They are kept apart because a search reads only one or two of them.
#[derive(Debug, Default)]
pub struct Index {
    pub position: Position,
    /// All folded names, each ending in a zero byte.
    pub(crate) text: String,
    /// Where each name starts in `text`, and one more for the end.
    pub(crate) start: Vec<u32>,
    /// The names as written, only for names that folding changed.
    pub(crate) originals: String,
    /// Where the name starts in `originals`, or `NONE`.
    pub(crate) original: Vec<u32>,
    pub(crate) id: Vec<u64>,
    pub(crate) parent: Vec<u64>,
    pub(crate) size: Vec<u64>,
    pub(crate) modified: Vec<u32>,
    pub(crate) attributes: Vec<u32>,

    // The rest is made from the arrays above, so it isn't saved
    /// The latest entry of each file, by record number.
    pub(crate) first: Vec<u32>,
    /// The next entry of the same file.
    pub(crate) next: Vec<u32>,
    /// The plain-letter spellings, and which entry each belongs to.
    pub(crate) spelled: String,
    pub(crate) spelled_start: Vec<u32>,
    pub(crate) spelled_entry: Vec<u32>,
    /// What `in_system_folder` has found out so far.
    pub(crate) system: Vec<AtomicU8>,
    pub(crate) gone: usize,
    /// Another number for every index, and for the same one after its entries got other numbers.
    pub(crate) numbering: u64,
}

/// The place of a file in the drive's file table. The rest of the id counts how often that place
/// was used again.
pub fn record_number(id: u64) -> u64 {
    id & 0xFFFF_FFFF_FFFF
}

/// Adds room in small steps. A `Vec` doubles, which would waste half the memory on a big drive.
fn push<T>(items: &mut Vec<T>, item: T) {
    if items.len() == items.capacity() {
        items.reserve_exact(items.len() / 16 + 1024);
    }
    items.push(item);
}

fn push_name(text: &mut String, name: &str) {
    if text.capacity() - text.len() <= name.len() {
        text.reserve_exact(text.len() / 16 + name.len() + 1024);
    }
    text.push_str(name);
    text.push('\0');
}

fn new_numbering() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Relaxed)
}

fn offset(text: &str) -> Result<u32, Full> {
    u32::try_from(text.len()).map_err(|_| Full)
}

impl Index {
    /// An empty index for a drive such as `C:`.
    pub fn new(drive: &str) -> Self {
        let mut index = Self {
            start: vec![0],
            numbering: new_numbering(),
            ..Self::default()
        };
        let top = Details {
            attributes: FOLDER,
            ..Details::default()
        };
        // Can't be full: this is the first name
        let _ = index.add(ROOT, ROOT, drive, top);
        index
    }

    /// How many names there are, without the drive itself.
    pub fn len(&self) -> usize {
        self.id.len() - self.gone - 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds one name. A file with several names is added once for each of them.
    pub fn add(&mut self, id: u64, parent: u64, name: &str, details: Details) -> Result<(), Full> {
        // The same result for plain letters, many times faster
        let folded = if name.is_ascii() {
            name.to_ascii_lowercase()
        } else {
            fold_name(name)
        };
        // Checked before anything changes, so a full index still works
        if self.text.len() + folded.len() >= NONE as usize
            || self.originals.len() + name.len() >= NONE as usize
            || record_number(id) >= u64::from(NONE)
        {
            return Err(Full);
        }
        // Two files can't have the same place in the file table, so the older one is gone
        if let Some(entry) = self.latest(id)
            && self.id[entry] != id
        {
            self.remove(self.id[entry]);
        }

        push_name(&mut self.text, &folded);
        push(&mut self.start, offset(&self.text)?);
        if folded == name {
            push(&mut self.original, NONE);
        } else {
            push(&mut self.original, offset(&self.originals)?);
            push_name(&mut self.originals, name);
        }
        push(&mut self.id, id);
        push(&mut self.parent, parent);
        push(&mut self.size, details.size);
        push(&mut self.modified, details.modified);
        push(
            &mut self.attributes,
            details.attributes | if details.old { OLD_DETAILS } else { 0 },
        );
        self.link(self.id.len() - 1)
    }

    /// Makes an entry findable by its file id and by its plain-letter spellings.
    fn link(&mut self, entry: usize) -> Result<(), Full> {
        let number = u32::try_from(entry).map_err(|_| Full)?;
        push(&mut self.system, AtomicU8::new(UNKNOWN));
        // A saved index can hold removed names
        if self.id[entry] == GONE {
            self.gone += 1;
            push(&mut self.next, NONE);
            return Ok(());
        }
        let record = record_number(self.id[entry]) as usize;
        if record >= self.first.len() {
            if record >= self.first.capacity() {
                self.first
                    .reserve_exact(record + record / 16 + 1024 - self.first.len());
            }
            self.first.resize(record + 1, NONE);
        }
        push(
            &mut self.next,
            std::mem::replace(&mut self.first[record], number),
        );
        for spelling in ascii_spellings(self.folded(entry)) {
            self.spelled_start.push(offset(&self.spelled)?);
            self.spelled_entry.push(number);
            push_name(&mut self.spelled, &spelling);
        }
        Ok(())
    }

    /// Removes a file with all its names.
    pub fn remove(&mut self, id: u64) {
        let entries: Vec<usize> = self.entries(id).collect();
        if entries.is_empty() || id == ROOT {
            return;
        }
        for &entry in &entries {
            self.id[entry] = GONE;
        }
        self.first[record_number(id) as usize] = NONE;
        self.gone += entries.len();
        if self.gone > self.id.len() / 10 {
            self.drop_gone();
        }
    }

    /// Gives a file exactly these names, each with the id of its folder.
    pub fn set_names<S: AsRef<str>>(
        &mut self,
        id: u64,
        names: &[(u64, S)],
        details: Details,
    ) -> Result<(), Full> {
        let known: Vec<(u64, &str)> = self.names_of(id).collect();
        let same = known.len() == names.len()
            && names
                .iter()
                .all(|(parent, name)| known.contains(&(*parent, name.as_ref())));
        if same {
            self.set_details(id, details);
            return Ok(());
        }

        let before = self.entry(id).map(|entry| self.in_system_folder(entry));
        self.remove(id);
        for (parent, name) in names {
            self.add(id, *parent, name.as_ref(), details)?;
        }
        // Everything inside a folder that moved in or out of a system folder moved with it
        let after = self.entry(id).map(|entry| self.in_system_folder(entry));
        if details.attributes & FOLDER != 0 && before.is_some() && before != after {
            self.system
                .iter_mut()
                .for_each(|answer| *answer.get_mut() = UNKNOWN);
        }
        Ok(())
    }

    /// The folder and name of each name this file has.
    pub fn names_of(&self, id: u64) -> impl Iterator<Item = (u64, &str)> {
        self.entries(id)
            .map(|entry| (self.parent[entry], self.name(entry)))
    }

    pub fn details(&self, id: u64) -> Option<Details> {
        self.entry(id).map(|entry| self.details_at(entry))
    }

    pub fn set_details(&mut self, id: u64, details: Details) {
        let entries: Vec<usize> = self.entries(id).collect();
        for entry in entries {
            self.size[entry] = details.size;
            self.modified[entry] = details.modified;
            self.attributes[entry] = details.attributes | if details.old { OLD_DETAILS } else { 0 };
        }
    }

    /// Every name on the drive, in no particular order.
    pub fn names(&self) -> impl Iterator<Item = Name<'_>> {
        let entries = (TOP + 1..self.id.len()).filter(|&entry| self.id[entry] != GONE);
        entries.map(|entry| Name {
            id: self.id[entry],
            parent: self.parent[entry],
            name: self.name(entry),
            is_folder: self.is_folder(entry),
        })
    }

    pub(crate) fn details_at(&self, entry: usize) -> Details {
        let attributes = self.attributes[entry];
        Details {
            size: self.size[entry],
            modified: self.modified[entry],
            attributes: attributes & !OLD_DETAILS,
            old: attributes & OLD_DETAILS != 0,
        }
    }

    pub(crate) fn is_folder(&self, entry: usize) -> bool {
        self.attributes[entry] & FOLDER != 0
    }

    pub(crate) fn folded(&self, entry: usize) -> &str {
        &self.text[self.start[entry] as usize..self.start[entry + 1] as usize - 1]
    }

    fn name(&self, entry: usize) -> &str {
        if self.original[entry] == NONE {
            return self.folded(entry);
        }
        let from = &self.originals[self.original[entry] as usize..];
        from.split_once('\0').map_or(from, |(name, _)| name)
    }

    /// The newest entry at this file's place in the file table. It can belong to an older file.
    fn latest(&self, id: u64) -> Option<usize> {
        let entry = *self.first.get(record_number(id) as usize)?;
        (entry != NONE).then_some(entry as usize)
    }

    /// The entry of a file or folder. For a file with several names it is one of them.
    pub(crate) fn entry(&self, id: u64) -> Option<usize> {
        self.latest(id).filter(|&entry| self.id[entry] == id)
    }

    fn entries(&self, id: u64) -> impl Iterator<Item = usize> {
        std::iter::successors(self.entry(id), |&entry| {
            let next = self.next[entry];
            (next != NONE).then_some(next as usize)
        })
    }

    /// The full path as Windows writes it, or `None` when a folder above it isn't known.
    pub(crate) fn path(&self, entry: usize) -> Option<String> {
        self.join(entry, Self::name)
    }

    pub(crate) fn folded_path(&self, entry: usize) -> Option<String> {
        self.join(entry, Self::folded)
    }

    fn join<'a>(&'a self, entry: usize, name: fn(&'a Self, usize) -> &'a str) -> Option<String> {
        let mut way = vec![name(self, entry)];
        let mut at = entry;
        while at != TOP {
            at = self.entry(self.parent[at])?;
            way.push(name(self, at));
            if way.len() > DEEPEST {
                return None;
            }
        }
        way.reverse();
        Some(way.join("\\"))
    }

    /// `None` when the way up to the drive is broken. That goes for everything in NTFS' own
    /// `$Extend` folder, where Windows keeps some deleted files, so those are never shown.
    pub(crate) fn in_system_folder(&self, entry: usize) -> Option<bool> {
        self.inherited(&self.system, entry, |entry| {
            let at_the_top = self.parent[entry] == ROOT;
            self.is_folder(entry) && is_system_folder(self.folded(entry), at_the_top)
        })
    }

    /// Answers a question where a yes for a folder is also a yes for everything in it. The answers
    /// are remembered, because millions of files share the same few folders.
    pub(crate) fn inherited(
        &self,
        answers: &[AtomicU8],
        entry: usize,
        is_yes: impl Fn(usize) -> bool,
    ) -> Option<bool> {
        let mut unknown = Vec::new();
        let mut at = entry;
        let mut answer = loop {
            match answers[at].load(Relaxed) {
                UNKNOWN => unknown.push(at),
                known => break known == YES,
            }
            if at == TOP {
                break false;
            }
            if unknown.len() > DEEPEST {
                return None;
            }
            at = self.entry(self.parent[at])?;
        };
        for &entry in unknown.iter().rev() {
            answer = answer || is_yes(entry);
            answers[entry].store(if answer { YES } else { NO }, Relaxed);
        }
        Some(answer)
    }

    /// Takes out the entries of removed names. This changes the number of nearly every entry.
    fn drop_gone(&mut self) {
        let stays: Vec<bool> = self.id.iter().map(|&id| id != GONE).collect();
        let entries = || (0..stays.len()).filter(|&entry| stays[entry]);

        let mut text = String::with_capacity(self.text.len());
        let mut start = Vec::with_capacity(self.start.len());
        let mut originals = String::with_capacity(self.originals.len());
        let mut original = Vec::with_capacity(self.original.len());
        start.push(0);
        for entry in entries() {
            push_name(&mut text, self.folded(entry));
            start.push(text.len() as u32); // shorter than before, so it fits
            if self.original[entry] == NONE {
                original.push(NONE);
            } else {
                original.push(originals.len() as u32);
                push_name(&mut originals, self.name(entry));
            }
        }
        (self.text, self.start) = (text, start);
        (self.originals, self.original) = (originals, original);

        fn keep<T>(items: &mut Vec<T>, stays: &[bool]) {
            let mut stays = stays.iter();
            items.retain(|_| stays.next() == Some(&true));
        }
        keep(&mut self.id, &stays);
        keep(&mut self.parent, &stays);
        keep(&mut self.size, &stays);
        keep(&mut self.modified, &stays);
        keep(&mut self.attributes, &stays);
        // Can't be full: there are fewer names than before
        let _ = self.link_all();
    }

    /// Makes everything that isn't saved.
    pub(crate) fn link_all(&mut self) -> Result<(), Full> {
        self.first.fill(NONE);
        self.next.clear();
        self.system.clear();
        self.spelled.clear();
        self.spelled_start.clear();
        self.spelled_entry.clear();
        self.gone = 0;
        self.numbering = new_numbering();
        (0..self.id.len()).try_for_each(|entry| self.link(entry))
    }
}

const UNKNOWN: u8 = 0;
const NO: u8 = 1;
const YES: u8 = 2;
