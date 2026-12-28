//! Comparing a query with every name in the index, and putting the best ones first.

use std::{ops::Range, sync::atomic::AtomicU8};

use memchr::memmem::Finder;
use rayon::prelude::*;

use crate::{
    index::{Details, GONE, Index},
    query::{Fit, Part, Query, any_form},
};

/// How many entries one core takes at a time.
const BATCH: usize = 1 << 14;

#[derive(Debug, Default)]
pub struct Results {
    /// Everything that was found, also when there are fewer rows.
    pub total: usize,
    /// How many of those come last, under their own heading, because they are in a system folder.
    pub in_system_folders: usize,
    /// The best ones, in order.
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Which of the searched drives it is on.
    pub drive: usize,
    pub id: u64,
    pub path: String,
    pub is_folder: bool,
    pub details: Details,
    /// This row belongs under the heading for system folders.
    pub in_system_folder: bool,
}

/// The order of the results. The best group is the smallest number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    group: u8,
    /// Newest first.
    age: u32,
    drive: u8,
    entry: u32,
}

/// The first of the groups for system folders.
const SYSTEM: u8 = 4;

/// Everything that a search found. It stays the same while files change, so nobody who scrolls
/// through it misses a file or sees one twice.
#[derive(Debug, Default)]
pub struct Hits {
    ranks: Vec<Rank>,
    /// The best ones are in order, up to here.
    sorted: usize,
    in_system_folders: usize,
    /// Which numbering of the entries `ranks` goes by, for every drive.
    numbering: Vec<u64>,
}

/// Finds everything that fits on these drives. Gives up when `is_old` says that nobody waits for
/// the answer any more.
pub fn search(drives: &[&Index], query: &Query, is_old: impl Fn() -> bool + Sync) -> Option<Hits> {
    let mut ranks = Vec::new();
    let searched = if query.is_empty() { &[] } else { drives };
    for (drive, index) in searched.iter().enumerate() {
        let search = Search::new(index, drive as u8, query);
        let batches = (0..index.id.len().div_ceil(BATCH)).into_par_iter();
        ranks.par_extend(batches.flat_map_iter(|batch| {
            let mut ranks = Vec::new();
            if !is_old() {
                // The first entry is the drive itself
                let first = (batch * BATCH).max(1);
                let entries = first..index.id.len().min((batch + 1) * BATCH);
                search.candidates(entries, |entry| ranks.extend(search.rank(entry)));
            }
            ranks
        }));
        search.spelled_candidates(|entry| ranks.extend(search.rank(entry)));
        if is_old() {
            return None;
        }
    }
    let in_system_folders = ranks.iter().filter(|rank| rank.group >= SYSTEM).count();
    Some(Hits {
        ranks,
        sorted: 0,
        in_system_folders,
        numbering: drives.iter().map(|index| index.numbering).collect(),
    })
}

impl Hits {
    pub fn total(&self) -> usize {
        self.ranks.len()
    }

    /// How many come last, under their own heading, because they are in a system folder.
    pub fn in_system_folders(&self) -> usize {
        self.in_system_folders
    }

    /// The rows in this part of the list, with nothing where a file is gone by now. `None` when
    /// the search must be done again, because a drive gave its entries other numbers.
    pub fn rows(&mut self, drives: &[&Index], wanted: Range<usize>) -> Option<Vec<Option<Row>>> {
        if !self.is_about(drives) {
            return None;
        }
        let end = wanted.end.min(self.ranks.len());
        self.sort(end);
        let ranks = &self.ranks[wanted.start.min(end)..end];
        Some(ranks.iter().map(|rank| row(drives, *rank)).collect())
    }

    /// Moves the first rows to the right place after their dates were read again.
    pub fn sort_again(&mut self, drives: &[&Index], first: usize) {
        if !self.is_about(drives) {
            return;
        }
        for rank in self.ranks.iter_mut().take(first) {
            let age = age(drives[usize::from(rank.drive)], rank.entry as usize);
            if rank.age != age {
                rank.age = age;
                self.sorted = 0;
            }
        }
    }

    fn is_about(&self, drives: &[&Index]) -> bool {
        let now = drives.iter().map(|index| index.numbering);
        now.eq(self.numbering.iter().copied())
    }

    /// Whoever types only needs the first rows, and those are found without sorting a million
    /// others. The rest is sorted when somebody scrolls that far.
    fn sort(&mut self, end: usize) {
        if end <= self.sorted {
            return;
        }
        if self.sorted > 0 || end == self.ranks.len() {
            self.ranks[self.sorted..].par_sort_unstable();
            self.sorted = self.ranks.len();
        } else {
            self.ranks.select_nth_unstable(end);
            self.ranks[..end].par_sort_unstable();
            self.sorted = end;
        }
    }
}

fn age(index: &Index, entry: usize) -> u32 {
    u32::MAX - index.modified[entry]
}

fn row(drives: &[&Index], rank: Rank) -> Option<Row> {
    let drive = usize::from(rank.drive);
    let (index, entry) = (drives[drive], rank.entry as usize);
    if index.id[entry] == GONE {
        return None;
    }
    Some(Row {
        drive,
        id: index.id[entry],
        path: index.path(entry)?,
        is_folder: index.is_folder(entry),
        details: index.details_at(entry),
        in_system_folder: rank.group >= SYSTEM,
    })
}

impl Index {
    /// Finds everything that fits, and gives back the best `limit` of them.
    pub fn search(&self, query: &Query, limit: usize) -> Results {
        let mut hits = search(&[self], query, || false).unwrap_or_default();
        let rows = hits.rows(&[self], 0..limit).unwrap_or_default();
        Results {
            total: hits.total(),
            in_system_folders: hits.in_system_folders(),
            rows: rows.into_iter().flatten().collect(),
        }
    }
}

/// A question about folders, with room for the answer of every entry.
type Answers = Vec<AtomicU8>;

struct Search<'a> {
    index: &'a Index,
    drive: u8,
    query: &'a Query,
    /// The longest text that every result has in its name, to skip nearly all names quickly.
    literal: Option<(Finder<'a>, &'a str)>,
    /// One list for every part, empty for parts that only look at the name.
    parts: Vec<(&'a Part, Answers)>,
    without: Vec<(&'a Part, Answers)>,
    inside: Vec<(&'a str, Answers)>,
    hidden: Vec<(&'a str, Answers)>,
}

impl<'a> Search<'a> {
    fn new(index: &'a Index, drive: u8, query: &'a Query) -> Self {
        let unknown = || {
            index
                .id
                .iter()
                .map(|_| AtomicU8::new(0))
                .collect::<Answers>()
        };
        let with_answers = |parts: &'a [Part]| -> Vec<(&'a Part, Answers)> {
            let answers = |part: &Part| {
                if part.whole_path {
                    unknown()
                } else {
                    Vec::new()
                }
            };
            parts.iter().map(|part| (part, answers(part))).collect()
        };
        let folders = |folders: &'a [String]| -> Vec<(&'a str, Answers)> {
            let folders = folders.iter();
            folders.map(|folder| (&**folder, unknown())).collect()
        };
        let names = query.parts.iter().filter(|part| !part.whole_path);
        let literal = names
            .map(Part::longest_literal)
            .max_by_key(|literal| literal.len());
        let literal = literal.filter(|literal| !literal.is_empty());
        Self {
            index,
            drive,
            query,
            literal: literal.map(|literal| (Finder::new(literal), literal)),
            parts: with_answers(&query.parts),
            without: with_answers(&query.without),
            inside: folders(&query.inside),
            hidden: folders(&query.hidden),
        }
    }

    /// Goes through the entries that have the literal in their folded name.
    fn candidates(&self, entries: Range<usize>, mut visit: impl FnMut(usize)) {
        let Some((finder, _)) = &self.literal else {
            return entries.for_each(visit);
        };
        let text = self.index.text.as_bytes();
        let start = &self.index.start[..=entries.end];
        let end = start[entries.end] as usize;
        let mut entry = entries.start;
        while let Some(hit) = finder.find(&text[start[entry] as usize..end]) {
            let hit = start[entry] as usize + hit;
            entry += start[entry + 1..].partition_point(|&start| start as usize <= hit);
            visit(entry);
            entry += 1;
        }
    }

    /// Goes through the entries that have the literal only in a plain-letter spelling.
    fn spelled_candidates(&self, mut visit: impl FnMut(usize)) {
        let Some((finder, literal)) = &self.literal else {
            return;
        };
        let mut last = None;
        for hit in finder.find_iter(self.index.spelled.as_bytes()) {
            let spelling = self
                .index
                .spelled_start
                .partition_point(|&start| start as usize <= hit);
            let entry = self.index.spelled_entry[spelling - 1] as usize;
            if last != Some(entry) && !self.index.folded(entry).contains(literal) {
                visit(entry);
            }
            last = Some(entry);
        }
    }

    /// The place of an entry in the results, or `None` when it doesn't belong there.
    fn rank(&self, entry: usize) -> Option<Rank> {
        let (index, query) = (self.index, self.query);
        if index.id[entry] == GONE {
            return None;
        }
        let folded = index.folded(entry);
        let is_folder = index.is_folder(entry);
        if query.folders.is_some_and(|wanted| wanted != is_folder)
            || !query.extensions.is_empty() && (is_folder || !query.has_extension(folded))
        {
            return None;
        }

        let mut starts_name = false;
        let mut starts_words = true;
        for (part, answers) in &self.parts {
            let fit = self.fit(part, answers, entry, folded)?;
            starts_name |= fit == Fit::NameStart;
            starts_words &= fit != Fit::Inside;
        }
        if self
            .without
            .iter()
            .any(|(part, answers)| self.fit(part, answers, entry, folded).is_some())
            || !self
                .inside
                .iter()
                .all(|(folder, answers)| self.is_inside(folder, folder.is_ascii(), answers, entry))
            // Without the plain-letter spellings, or hiding "soren" would hide "søren" as well
            || self
                .hidden
                .iter()
                .any(|(folder, answers)| self.is_inside(folder, false, answers, entry))
        {
            return None;
        }

        let in_system_folder = index.in_system_folder(entry)?;
        let group = match (starts_name, starts_words) {
            _ if query.is_exactly(folded) => 0,
            (true, true) => 1,
            (false, true) => 2,
            (_, false) => 3,
        };
        let group = if group > 0 && in_system_folder {
            group + SYSTEM - 1
        } else {
            group
        };
        Some(Rank {
            group,
            age: age(index, entry),
            drive: self.drive,
            entry: entry as u32,
        })
    }

    fn fit(&self, part: &Part, answers: &Answers, entry: usize, folded: &str) -> Option<Fit> {
        if !part.whole_path {
            return part.fit(folded);
        }
        // Everything in a folder has the folder's path in its own
        let index = self.index;
        let in_folder = index.entry(index.parent[entry]).and_then(|folder| {
            index.inherited(answers, folder, |folder| {
                part.may_end_in(index.folded(folder))
                    && index
                        .folded_path(folder)
                        .is_some_and(|path| part.fits(&(path + "\\")))
            })
        });
        let fits = in_folder? || part.may_end_in(folded) && part.fits(&index.folded_path(entry)?);
        fits.then_some(Fit::WordStart)
    }

    /// `wanted` is a full path, or the last part of one. When it is `plain`, a folder that has it in
    /// a plain-letter spelling will do.
    fn is_inside(&self, wanted: &str, plain: bool, answers: &Answers, entry: usize) -> bool {
        let index = self.index;
        let last = wanted.rsplit('\\').next().unwrap_or_default();
        let is_wanted = |path: &str| {
            let above = path.strip_suffix(wanted);
            above.is_some_and(|above| above.is_empty() || above.ends_with('\\'))
        };
        let folder = index.entry(index.parent[entry]);
        let answer = folder.and_then(|folder| {
            index.inherited(answers, folder, |folder| {
                any_form(index.folded(folder), plain, |name| name == last)
                    && index
                        .folded_path(folder)
                        .is_some_and(|path| any_form(&path, plain, is_wanted))
            })
        });
        answer == Some(true)
    }
}
